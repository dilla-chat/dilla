//! The message composer (packages/ui Composer, Signal §5.6), built on Task 4's proof (`experiments/gpui-input-proof`):
//! gpui-component's `Textarea` with `submit_on_enter`, so Enter sends and Shift+Enter starts a new line, as on the web.
//! The owner swallows the `Enter` action the textarea propagates (else GPUI would also type its "\n" into the draft),
//! and Enter during an IME composition confirms it and never sends (the web's `isComposing`).
//!
//! Layout (Composer.css): 16px in from the sides and 14px above the window's edge, a bordered box with a 2px sweep, a row
//! (padding 6 6 4 12, 8px gaps: the `›` prompt, the field, `send ↵`) and a foot (padding 0 6 6, 2px gaps: attach, emoji,
//! code, then the typing text and the `⇧↵ new line` hint). The field grows with its lines from one (30px: 20px lines, 5px
//! above and below) up to the CSS cap of 13.75rem. Above the box: the slow-mode wait or the announcement channel's
//! read-only line (`.d-composer__notice`, 12.5px `--fg-2`); over it, the mention list; below it, the counter near the
//! 4000-byte budget.
//!
//! What the composer keeps: a draft per channel in the instance's encrypted store ([`dilla_client::features::drafts`]),
//! written as the text changes and read back when the channel is shown again; the typing signal (an "on" while text is
//! being written, an "off" when it is sent or emptied); the mention list (arrows, Tab and Enter choose, Escape closes);
//! Up in an empty field edits the newest own message.

use std::time::Duration;

use dilla_client::state::{Channel, ChannelId, Member};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement, Render, SharedString,
    StatefulInteractiveElement as _, Styled, Subscription, Task, WeakEntity, Window, div, px,
};
use gpui_component::input::{Enter, InputEvent, MoveDown, MoveUp, Textarea, TextareaState};

use dilla_desktop_ui::a11y::{Accessible, Role};
use dilla_desktop_ui::components::{Avatar, AvatarSize};
use dilla_desktop_ui::text::{line, line_height, paragraph};
use dilla_desktop_ui::tokens::{color, font, radius, text};
use dilla_desktop_ui::{Icon, IconName};

use crate::screens::dms::conversation::WAITING;
use crate::screens::messages::composing::{self, Blocked, MAX_LEN};
use crate::screens::messages::css::len;
use crate::screens::messages::mentions::{
    MentionMember, MentionOption, MentionRole, RoleInfo, channel_links, channel_options,
    channel_query, encode_channels, encode_mentions, mention_options, mention_query, mention_roles,
    offered_roles,
};
use crate::screens::messages::previews::{self, DraftPreviews};
use crate::screens::messages::shortcodes::{self, EmojiPicks, ShortcodeOption, shortcode_query};
use crate::screens::messages::{slow, typing, ui};
use crate::screens::{FocusNext, LABEL_TRACKING_WIDE};
use crate::slots::{self, SlotCx};
use crate::strings::{t, tf};
use crate::tracked_focus;
use dilla_client::state::emoji::RecentEntry;

/// Composer.css `.d-composer__input`: 20px lines, 5px above and below, at most 13.75rem (220px) high.
const FIELD_LINE: f32 = 20.0;
/// The free room above the box's top edge that its ledge reports (the area's gap above the box).
const LEDGE_ROOM: f32 = 12.0;

/// `field` (the box the textarea draws its text in, at the text's first line) with the typed text's line boxes recorded
/// for the R13 mask in the automation build ([`crate::automation::typed_text_probe`]); unchanged elsewhere.
pub(crate) fn typed_text(field: gpui::Div, value: &str, line: f32) -> gpui::Div {
    #[cfg(feature = "automation")]
    let field = field.child(crate::automation::typed_text_probe(
        value.to_owned(),
        text::INPUT,
        line,
    ));
    #[cfg(not(feature = "automation"))]
    let _ = (value, line);
    field
}
/// [`typed_text`] for a one-line input's editor: its value is one line box (it scrolls, never wraps).
pub(crate) fn typed_line(field: gpui::Div, value: &str, line: f32) -> gpui::Div {
    #[cfg(feature = "automation")]
    let field = field.child(crate::automation::typed_line_probe(
        value.to_owned(),
        text::INPUT,
        line,
    ));
    #[cfg(not(feature = "automation"))]
    let _ = (value, line);
    field
}

/// The face Chromium falls back to for the ⇧ and ↵ JetBrains Mono lacks (fontconfig's sans-serif on the reference
/// machine).
const SYMBOL_FALLBACK: &str = "DejaVu Sans";
const FIELD_PAD: f32 = 5.0;
const FIELD_MAX: f32 = 220.0;

/// How long a change waits before the draft is kept.
const DRAFT_DELAY: Duration = Duration::from_millis(400);

/// The rows the field grows to before it scrolls.
fn max_rows() -> usize {
    ((FIELD_MAX - 2.0 * FIELD_PAD) / FIELD_LINE).floor() as usize
}

/// What differs between the fields of the channel's composer, a thread's and a call's chat.
pub(crate) struct PlainField {
    /// Of its focus wrapper.
    pub id: &'static str,
    /// What a screen reader calls it.
    pub name: SharedString,
    pub placeholder: SharedString,
    /// Nothing can be typed.
    pub off: bool,
}

/// A composer's field: `input` as high as its lines (20px each), up to the cap, in a 30px minimum; soft-wrapped lines are
/// not counted.
pub(crate) fn plain_field(
    field: PlainField,
    input: &Entity<TextareaState>,
    cx: &gpui::App,
) -> gpui::Div {
    let state = input.read(cx);
    let value = state.value();
    let rows = value.split('\n').count().clamp(1, max_rows());
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .min_h(px(FIELD_LINE + 2.0 * FIELD_PAD))
        .py(px(FIELD_PAD))
        .text_size(text::INPUT)
        .line_height(px(FIELD_LINE))
        .font_family(font::MONO)
        .text_color(if field.off { color::FG_3 } else { color::FG })
        .child(tracked_focus(
            field.id,
            &state.focus_handle(cx),
            typed_text(
                div()
                    .relative()
                    .w_full()
                    .h(px(rows as f32 * FIELD_LINE))
                    .child(crate::screens::messages::textarea_origin(
                        // The textarea's own size sets 14px text; the field's 13px on its lines are set on it, which wins.
                        Textarea::new(input)
                            .aria_label(field.name)
                            .appearance(false)
                            .disabled(field.off)
                            .text_size(text::INPUT)
                            .line_height(px(FIELD_LINE))
                            .h(px(rows as f32 * FIELD_LINE)),
                    )),
                &value,
                FIELD_LINE,
            ),
        ))
        .children(value.is_empty().then(|| {
            let words = field.placeholder.clone();
            div()
                .debug_selector(move || words.to_string())
                .absolute()
                .left_0()
                .top(px(FIELD_PAD))
                .right_0()
                .flex()
                .child(line(field.placeholder, text::INPUT, FIELD_LINE, color::FG_FAINT).ellipsis())
        }))
}

/// The `send` at the end of a composer's row. Without a draft it is the disabled one (`--surface-hi`, `--fg-4`); a draft
/// that can be sent lights it up.
pub(crate) fn send_chip(id: &'static str, lit: bool) -> gpui::Stateful<gpui::Div> {
    let (bg, fg) = if lit {
        (color::ACCENT, color::ACCENT_INK)
    } else {
        (color::SURFACE_HI, color::FG_4)
    };
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .a11y(Role::Button, t("shell.composer.send"))
        .aria_keyshortcuts("Enter")
        // A `<button>` on the web: the keyboard reaches it too.
        .tab_index(0)
        .focus_visible(|s| s.shadow(dilla_desktop_ui::metrics::focus_ring()))
        .flex_none()
        .h(len(28.))
        .px(len(10.))
        .rounded(radius::ROW)
        .bg(bg)
        .flex()
        .items_center()
        .child(
            // JetBrains Mono has no ↵: Chromium draws it from fontconfig's fallback face, DejaVu Sans (0.838em).
            line(
                "send ↵",
                text::BTN,
                dilla_desktop_ui::text::root_line_height(text::BTN),
                fg,
            )
            .weight(font::WEIGHT_DISPLAY)
            .fallback(SYMBOL_FALLBACK),
        )
}

/// Emitted when the person sends the draft: its text, as it is posted (mentions encoded, a leading `//` folded), and the
/// attachments taken from the channel's tray (Task 12's `take_for_send`; empty when there are none).
pub struct Sent {
    pub posted: String,
    pub files: Vec<dilla_client::features::attachments::Descriptor>,
    /// What stood in the field, which the person gets back if the post is refused.
    pub typed: String,
}

pub struct Composer {
    pub input: Entity<TextareaState>,
    /// `#general`: the placeholder names the channel.
    target: SharedString,
    /// What the composer's slots (`slots::composer_*`) are drawn with.
    slots: SlotCx,
    /// The channel whose draft the field holds.
    loaded: Option<ChannelId>,
    /// The mention list's chosen line, and the `@` whose list the person closed.
    mentions: MentionPicker,
    /// The pending draft write, and the one-second tick while slow mode counts down.
    /// The text `used` was worked out for, and the bytes of it as posted (mentions encoded).
    /// When this composer first drew (unix seconds): only own posts from then on start slow mode's wait.
    opened_s: Option<u64>,
    /// Slow mode's wait after a post that is ahead of the clock ([`composing::Slow::hold`]).
    slow_held: Option<(u64, u64)>,
    /// The message the reply bar aimed this field at when it last drew: a new target takes the keyboard.
    reply_seen: Option<dilla_client::state::MessageId>,
    /// Tracks the box, so the ring follows the focus anywhere in it (Composer.css `.d-composer__box:focus-within`): the
    /// field, the foot tools and the send button.
    box_focus: FocusHandle,
    used_for: SharedString,
    used: usize,
    save: Option<Task<()>>,
    tick: Option<Task<()>>,
    /// The draft's links that get a link preview card, asked for 600 ms after typing stops (or at once on a paste).
    previews: DraftPreviews,
    /// The composer's inner width as last laid out: the draft's link cards are wrapped for it.
    column: Option<gpui::Pixels>,
    /// Whether the typing sweep was drawn when the field last drew, and the timer that ends its fade-out.
    sweep_on: bool,
    sweep_out: Option<Task<()>>,
    /// The window the field is drawn in ([`Composer::let_go`] empties it there).
    window: gpui::AnyWindowHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Sent> for Composer {}

impl Focusable for Composer {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }
}

/// Whether the viewer may mention everyone in `channel`, and the server's roles a mention can name (`offeredRoles`
/// filters them): ComposerArea.tsx's `broadcast`, `bits & mentionEveryone` with `bits` from `useChannelBits` (the
/// channel's overwrites applied; the owner and an administrator hold every bit). While the bits are unknown the web's
/// shell rule stands (Shell.tsx `broadcast = channel !== null`): any server channel offers it, a DM never does.
pub(crate) fn mention_rights(
    state: &dilla_client::state::AppState,
    channel: Option<ChannelId>,
) -> (bool, Vec<RoleInfo>) {
    use dilla_client::features::roles::{perm, viewer_channel_bits};
    let Some((channel, community)) =
        channel.and_then(|c| state.channel(c).map(|ch| (c, ch.community_id)))
    else {
        return (false, Vec::new());
    };
    let roles: Vec<RoleInfo> = state
        .roles
        .roles_of(community)
        .iter()
        .map(|r| RoleInfo {
            id: dilla_client::features::server_admin::hex_id(&r.id),
            name: r.name.clone(),
            position: r.position,
            mentionable: r.mentionable,
        })
        .collect();
    let broadcast = viewer_channel_bits(state, channel)
        .is_none_or(|bits| bits & u64::from(perm::MENTION_EVERYONE) != 0);
    (broadcast, roles)
}

/// The draft as posted (ComposerArea.tsx `encodeMentions(value, encodeWith, broadcast, roleMentions)`): member names,
/// @everyone and @here when `broadcast`, and the offered roles, encoded back to their tokens.
pub(crate) fn encode_draft(
    raw: &str,
    members: &[MentionMember],
    broadcast: bool,
    roles: &[RoleInfo],
) -> String {
    let usernames: Vec<&str> = members.iter().map(|m| m.username.as_str()).collect();
    let role_mentions: Vec<MentionRole> =
        mention_roles(&offered_roles(roles, broadcast), &usernames);
    encode_mentions(raw, members, broadcast, &role_mentions)
}

/// The members a mention can name in the open channel, without the viewer.
pub(crate) fn candidates(slots: &SlotCx) -> Vec<Member> {
    let state = &slots.state;
    let me = state.account.user_id;
    slots
        .channel
        .and_then(|c| state.channel(c))
        .and_then(|c| state.members.get(&c.community_id))
        .map(|m| {
            m.iter()
                .filter(|m| Some(m.user_id) != me)
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

/// What `raw` is posted as from a composer aimed at `slots`' channel: the channel's members, @everyone and @here when its
/// bits allow, and its offered roles, encoded back to their tokens. The channel's composer and a thread's both send this.
pub(crate) fn encode_for(slots: &SlotCx, raw: &str, picks: &EmojiPicks) -> String {
    // The custom emoji this composer inserted become their tokens first: a `:name:` the person typed by hand stays text.
    let raw = &shortcodes::encode_emoji(raw, picks);
    let members: Vec<MentionMember> = candidates(slots)
        .iter()
        .filter(|m| !m.username.is_empty())
        .map(|m| MentionMember {
            user_id: m.user_id.hex(),
            username: m.username.clone(),
        })
        .collect();
    let (broadcast, roles) = mention_rights(&slots.state, slots.channel);
    let text = encode_draft(raw, &members, broadcast, &roles);
    // `#name` links: the channels of this channel's community the sender may see (a DM has none).
    let community = slots
        .channel
        .and_then(|c| slots.state.channel(c))
        .map(|c| c.community_id);
    encode_channels(&text, &channel_links(&slots.state, community))
}

/// What a [`MentionOption`]'s `id` starts with when it is a channel (`c-<hex>`), as `m-` marks a member.
pub(crate) const CHANNEL_ID_PREFIX: &str = "c-";

/// What opened the list: the `@` of a person, the `#` of a channel or the `:` of an emoji.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Trigger {
    At,
    Hash,
    Colon,
}

/// What the caret is on for the list: the `@`, `#` or `:` it follows, the text after it, and which of the three it is.
fn list_query(value: &str, caret: usize) -> Option<(usize, String, Trigger)> {
    mention_query(value, caret)
        .map(|(start, q)| (start, q, Trigger::At))
        .or_else(|| channel_query(value, caret).map(|(start, q)| (start, q, Trigger::Hash)))
        .or_else(|| shortcode_query(value, caret).map(|(start, q)| (start, q, Trigger::Colon)))
}

/// What an emoji line's `id` starts with (`e-u` a Unicode emoji, `e-c-<hex>` a custom one of the server).
pub(crate) const EMOJI_ID_PREFIX: &str = "e-";

/// Whether the list `options` offers channels (it never mixes them with people).
pub(crate) fn is_channel_list(options: &[MentionOption]) -> bool {
    options
        .first()
        .is_some_and(|o| o.id.starts_with(CHANNEL_ID_PREFIX))
}

/// Whether the list `options` offers emoji (a `:shortcode` list).
pub(crate) fn is_emoji_list(options: &[MentionOption]) -> bool {
    options
        .first()
        .is_some_and(|o| o.id.starts_with(EMOJI_ID_PREFIX))
}

/// The probe id of the list `options`: `channel-list` for channels, `emoji-list` for emoji, `mention-list` for people.
pub(crate) fn list_probe(options: &[MentionOption]) -> &'static str {
    if is_channel_list(options) {
        "channel-list"
    } else if is_emoji_list(options) {
        "emoji-list"
    } else {
        "mention-list"
    }
}

/// The custom emoji of the channel's community, and the person's default skin tone.
fn emoji_catalog(
    slots: &SlotCx,
) -> (
    &[dilla_client::state::emoji::CustomEmoji],
    Option<dilla_emoji::Tone>,
) {
    let community = slots
        .channel
        .and_then(|c| slots.state.channel(c))
        .map(|c| c.community_id);
    let custom = community
        .and_then(|c| slots.state.emoji.catalogs.get(&c))
        .map_or(&[][..], Vec::as_slice);
    (custom, slots.state.emoji.tone)
}

/// The `:shortcode` list's lines for `query`.
fn emoji_lines(slots: &SlotCx, query: &str) -> Vec<MentionOption> {
    let (custom, tone) = emoji_catalog(slots);
    shortcodes::options(query, custom, tone)
        .into_iter()
        .map(|o| match o {
            ShortcodeOption::Unicode(emoji) => {
                let entry = dilla_emoji::lookup(emoji).map(|(e, _)| e);
                MentionOption {
                    id: format!("{EMOJI_ID_PREFIX}u"),
                    primary: entry
                        .and_then(|e| e.shortcodes.first())
                        .map_or_else(String::new, |c| format!(":{c}:")),
                    secondary: entry.map_or_else(String::new, |e| e.name.to_owned()),
                    insert: format!("{emoji} "),
                }
            }
            ShortcodeOption::Custom { id, shown, .. } => MentionOption {
                id: format!(
                    "{EMOJI_ID_PREFIX}c-{}",
                    crate::screens::messages::mentions::hex16(&id)
                ),
                primary: format!(":{shown}:"),
                secondary: t("emoji.category.custom").to_owned(),
                insert: format!(":{shown}: "),
            },
        })
        .collect()
}

/// The mention list's state for one composer (the channel's, or a thread's): the chosen line and the `@` whose list the
/// person closed. Both composers read their lines, take their keys and insert a choice through it, so the two lists
/// behave alike. The list is drawn by [`mention_list`].
#[derive(Default)]
pub(crate) struct MentionPicker {
    active: usize,
    dismissed: Option<usize>,
    /// The custom emoji this composer inserted, so `:name:` is sent as the right token ([`shortcodes::encode_emoji`]).
    pub(crate) picks: EmojiPicks,
    /// The draft's length in characters when it last changed: a `:` that completes a shortcode is one typed character.
    chars: usize,
    /// The client the list was last offered for: an emoji it inserts is recorded as a recent pick through it.
    client: std::cell::RefCell<Option<std::rc::Rc<dilla_client::Client>>>,
}

impl MentionPicker {
    /// Another conversation: nothing is chosen or closed.
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    /// The field changed: the choice goes back to the first line.
    pub(crate) fn typed(&mut self) {
        self.active = 0;
    }

    /// The chosen line among `n` (what the list highlights).
    pub(crate) fn shown(&self, n: usize) -> usize {
        self.active.min(n.saturating_sub(1))
    }

    /// The chosen line, for Enter.
    pub(crate) fn chosen(&self, options: &[MentionOption]) -> Option<MentionOption> {
        options.get(self.shown(options.len())).cloned()
    }

    /// The list's lines for the `@query` before the caret of `input`, over `slots`' channel: empty when it is closed.
    pub(crate) fn options(
        &self,
        input: &Entity<TextareaState>,
        slots: &SlotCx,
        cx: &gpui::App,
    ) -> Vec<MentionOption> {
        *self.client.borrow_mut() = slots.client.clone();
        let state = input.read(cx);
        let value = state.value();
        if !value.contains('@') && !value.contains('#') && !value.contains(':') {
            return Vec::new();
        }
        let caret = chars_of_byte(&value, state.cursor());
        let Some((start, query, trigger)) = list_query(&value, caret) else {
            return Vec::new();
        };
        if self.dismissed == Some(start) {
            return Vec::new();
        }
        if trigger == Trigger::Colon {
            return emoji_lines(slots, &query);
        }
        if trigger == Trigger::Hash {
            // `#name`: the channels of this channel's community (a DM has none, so no list).
            let Some(community) = slots
                .channel
                .and_then(|c| slots.state.channel(c))
                .map(|c| c.community_id)
            else {
                return Vec::new();
            };
            return channel_options(&slots.state, community, &query)
                .into_iter()
                .map(|o| MentionOption {
                    id: format!("{CHANNEL_ID_PREFIX}{}", o.id.hex()),
                    primary: o.label,
                    secondary: String::new(),
                    insert: o.insert,
                })
                .collect();
        }
        let (broadcast, roles) = mention_rights(&slots.state, slots.channel);
        mention_options(
            &query,
            &candidates(slots),
            broadcast,
            &offered_roles(&roles, broadcast),
        )
    }

    /// One navigation key for the open list `options` (arrows move, Tab chooses, Escape closes); false for any other key.
    pub(crate) fn nav(
        &mut self,
        key: &str,
        options: &[MentionOption],
        input: &Entity<TextareaState>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> bool {
        let n = options.len();
        if n == 0 {
            return false;
        }
        match key {
            "down" => self.active = (self.active + 1) % n,
            "up" => self.active = (self.active + n - 1) % n,
            "tab" => {
                let option = options[self.active.min(n - 1)].clone();
                self.insert(&option, input, window, cx);
            }
            "escape" => {
                let (value, caret) = {
                    let s = input.read(cx);
                    (s.value(), chars_of_byte(&s.value(), s.cursor()))
                };
                self.dismissed = list_query(&value, caret).map(|(start, _, _)| start);
            }
            _ => return false,
        }
        true
    }

    /// Replaces the `@query` before the caret with the option's text (`@name `).
    pub(crate) fn insert(
        &mut self,
        option: &MentionOption,
        input: &Entity<TextareaState>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        let (value, caret) = {
            let s = input.read(cx);
            (s.value().to_string(), chars_of_byte(&s.value(), s.cursor()))
        };
        let Some((start, _, _)) = list_query(&value, caret) else {
            return;
        };
        let (a, b) = (byte_of_char(&value, start), byte_of_char(&value, caret));
        let next = format!("{}{}{}", &value[..a], option.insert, &value[b..]);
        let at = chars_of_byte(&next, a + option.insert.len());
        self.dismissed = Some(start);
        self.picks.changed(&value);
        let custom = option
            .id
            .strip_prefix(&format!("{EMOJI_ID_PREFIX}c-"))
            .and_then(crate::screens::messages::mentions::unhex16);
        // The line types the `shown` name (`party~2` for a later emoji whose name an earlier one has); the token carries
        // the name before the `~`.
        let typed = option.insert.trim().trim_matches(':').to_owned();
        let name = typed.split('~').next().unwrap_or_default().to_owned();
        // The `:name:` of a custom emoji is bound to the characters the line inserted; its trailing space is not part of it.
        self.picks.replaced(start, caret, &option.insert);
        if let Some(id) = custom {
            self.picks.bind(
                &typed,
                &name,
                id,
                (start, start + typed.chars().count() + 2),
            );
        }
        self.recorded(&option.id, option.insert.trim(), custom, cx);
        self.chars = next.chars().count();
        set_input_text(input, &next, Some(at), window, cx);
    }

    /// Records an emoji the list inserted as a recent pick (the same off-thread path as the picker's).
    fn recorded(&self, id: &str, emoji: &str, custom: Option<[u8; 16]>, cx: &mut gpui::App) {
        let entry = match custom {
            Some(id) => RecentEntry::Custom(id),
            None if id.starts_with(EMOJI_ID_PREFIX) => RecentEntry::Unicode(emoji.to_owned()),
            None => return,
        };
        if let Some(client) = self.client.borrow().as_ref() {
            crate::screens::reactions::picker::record_recent(client, entry, cx);
        }
    }

    /// The field changed: a colon that closes a whole `:shortcode:` (typed, not pasted) turns it into its emoji, or, for a
    /// custom emoji, remembers which one the `:name:` is.
    pub(crate) fn after_change(
        &mut self,
        input: &Entity<TextareaState>,
        slots: &SlotCx,
        picked: Vec<(String, [u8; 16])>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        *self.client.borrow_mut() = slots.client.clone();
        let (value, caret) = {
            let s = input.read(cx);
            (s.value().to_string(), chars_of_byte(&s.value(), s.cursor()))
        };
        // The edit moves or drops the picks it passed or touched; what the emoji picker typed in is bound to where it landed.
        let region = self.picks.changed(&value);
        for (name, id) in picked {
            self.picks.bind(&name, &name, id, region);
        }
        let count = value.chars().count();
        let typed_one = count == self.chars + 1;
        self.chars = count;
        if !typed_one || !value.contains(':') {
            return;
        }
        let (custom, tone) = emoji_catalog(slots);
        let Some((range, found)) = shortcodes::complete_on_colon(&value, caret, custom, tone)
        else {
            return;
        };
        match found {
            ShortcodeOption::Unicode(emoji) => {
                let (a, b) = (
                    byte_of_char(&value, range.start),
                    byte_of_char(&value, range.end),
                );
                let next = format!("{}{emoji}{}", &value[..a], &value[b..]);
                let at = chars_of_byte(&next, a + emoji.len());
                self.picks.replaced(range.start, range.end, emoji);
                self.recorded(&format!("{EMOJI_ID_PREFIX}u"), emoji, None, cx);
                self.chars = next.chars().count();
                set_input_text(input, &next, Some(at), window, cx);
            }
            ShortcodeOption::Custom { id, name, .. } => {
                // Typed by hand, the colon completed it: its `:name:` stays where it was typed, in the case it was typed,
                // now bound; the token carries the catalog's spelling.
                let typed: String = value
                    .chars()
                    .skip(range.start + 1)
                    .take(range.end - range.start - 2)
                    .collect();
                self.picks.bind(&typed, &name, id, (range.start, range.end));
                self.recorded(&format!("{EMOJI_ID_PREFIX}c-"), &name, Some(id), cx);
            }
        }
    }
}

/// A line of no height across the composer that tells it its inner width when that is not `known`.
fn column_probe(composer: gpui::WeakEntity<Composer>, known: Option<gpui::Pixels>) -> gpui::Div {
    div().w_full().relative().child(
        gpui::canvas(
            move |bounds, _, cx| {
                // Down to a whole pixel: these bounds are snapped to the device's grid, and a line that only just fits
                // the rounded-up width would end in "…".
                let width = bounds.size.width.floor();
                if known != Some(width) {
                    cx.defer(move |cx| {
                        let _ = composer.update(cx, |this, cx| {
                            this.column = Some(width);
                            cx.notify();
                        });
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full(),
    )
}

/// Sets `input`'s text and, when asked, the caret (in characters).
pub(crate) fn set_input_text(
    input: &Entity<TextareaState>,
    text: &str,
    caret: Option<usize>,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let text = text.to_owned();
    input.update(cx, |s, cx| {
        s.set_value(text.clone(), window, cx);
        if let Some(c) = caret {
            let pos = text.chars().take(c).fold((0u32, 0u32), |(line, col), ch| {
                if ch == '\n' {
                    (line + 1, 0)
                } else {
                    (line, col + 1)
                }
            });
            s.set_cursor_position(
                gpui_component::input::Position {
                    line: pos.0,
                    character: pos.1,
                },
                window,
                cx,
            );
        }
    });
}

fn byte_of_char(s: &str, chars: usize) -> usize {
    s.char_indices().nth(chars).map_or(s.len(), |(i, _)| i)
}

fn chars_of_byte(s: &str, byte: usize) -> usize {
    s[..byte.min(s.len())].chars().count()
}

/// The channel's composer of a window, for [`keep_typed`].
struct ChannelField(WeakEntity<Composer>);

/// `window` closes, or the app quits: what was typed in the channel's field in the last [`DRAFT_DELAY`] is its draft now.
/// A thread's field writes its draft with every change (`threads::view`, `on_input_event`).
pub fn keep_typed(window: gpui::WindowId, cx: &mut gpui::App) {
    let field = crate::per_window::get::<ChannelField>(window, cx).map(|f| f.0.clone());
    if let Some(composer) = field.and_then(|f| f.upgrade()) {
        composer.update(cx, |composer, cx| composer.flush_draft(cx));
    }
}

impl Composer {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = ChannelField(cx.weak_entity());
        crate::per_window::set(window.window_handle().window_id(), Some(field), cx);
        let input = cx.new(|cx| TextareaState::new(window, cx).submit_on_enter(true));
        let sub = cx.subscribe_in(&input, window, Self::on_input_event);
        Self {
            input,
            target: SharedString::default(),
            slots: SlotCx::default(),
            loaded: None,
            mentions: MentionPicker::default(),
            opened_s: None,
            slow_held: None,
            reply_seen: None,
            box_focus: cx.focus_handle(),
            used_for: SharedString::default(),
            used: 0,
            save: None,
            tick: None,
            previews: DraftPreviews::default(),
            column: None,
            sweep_on: false,
            sweep_out: None,
            window: window.window_handle(),
            _subscriptions: vec![sub],
        }
    }

    /// The view the composer's slots draw for (the shell's state and selection).
    pub fn set_slots(&mut self, slots: SlotCx) {
        self.slots = slots;
    }

    /// The client this composer drew for is let go (`release::release_client`, a sign-out): nothing is kept of it. Its
    /// draft leaves the field (the next account never sees it), with no write of it: the pending write is dropped and
    /// the field is no channel's any more, so emptying it writes nothing either.
    pub fn let_go(&mut self, cx: &mut Context<Self>) {
        self.set_slots(SlotCx::default());
        self.save = None;
        self.loaded = None;
        self.mentions.reset();
        let (input, window) = (self.input.clone(), self.window);
        // The field is the window's: emptied once the update that released the client is done.
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                input.update(cx, |s, cx| s.set_value("", window, cx));
            });
        });
    }

    /// The channel the draft goes to (`#general`).
    pub fn set_target(&mut self, target: SharedString, cx: &mut Context<Self>) {
        if self.target != target {
            self.target = target;
            cx.notify();
        }
    }

    /// The channel the draft goes to, as the placeholder names it (`#general`).
    pub fn target(&self) -> &str {
        &self.target
    }

    pub fn value(&self, cx: &gpui::App) -> SharedString {
        self.input.read(cx).value()
    }

    fn channel(&self) -> Option<&Channel> {
        self.slots.channel.and_then(|c| self.slots.state.channel(c))
    }

    /// Writes the field's text as the draft of the channel it was loaded for (removing the key when it is empty).
    fn write_draft(&self, cx: &gpui::App) {
        let (Some(client), Some(channel)) = (&self.slots.client, self.loaded) else {
            return;
        };
        let value = self.input.read(cx).value();
        client.drafts().set_channel(channel, &value);
    }

    /// Writes the draft now instead of [`DRAFT_DELAY`] after the last key: the client is about to be let go, which drops
    /// what is not written ([`Composer::let_go`]).
    pub fn flush_draft(&mut self, cx: &gpui::App) {
        if self.save.take().is_some() {
            self.write_draft(cx);
        }
    }

    /// Posts to this channel that were refused before the outbox had them: what was typed comes back into the field, before
    /// what is there now. Whichever field shows the channel next takes it, also one of a window opened since.
    fn take_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(client), Some(channel)) = (self.slots.client.clone(), self.loaded) else {
            return;
        };
        let field = self.input.read(cx).focus_handle(cx);
        let wid = window.window_handle().window_id();
        // A command being filled in is text again, behind what comes back.
        let there = || {
            crate::screens::commands::chips::draft(&self.slots, &field, wid, cx)
                .unwrap_or_else(|| self.input.read(cx).value().to_string())
        };
        if let Some(whole) = client.messages().take_back(channel, there) {
            self.save = None;
            self.put_text(&whole, window, cx);
        }
    }

    /// `text` as if it had been typed: the command picker reads it anew.
    fn put_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_text(text, None, window, cx);
        let field = self.input.read(cx).focus_handle(cx);
        let wid = window.window_handle().window_id();
        crate::screens::commands::set_composer(wid, &field, cx);
        crate::screens::commands::draft_changed(wid, text, cx);
    }

    /// The channel changed: its draft is kept, the next one is read back into the field.
    fn switch_channel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.slots.channel;
        if self.loaded == next {
            return;
        }
        self.save = None;
        self.previews.clear();
        crate::screens::reactions::picker::close_message_grid(window, cx);
        let community = |c: Option<ChannelId>| {
            c.and_then(|c| self.slots.state.channel(c))
                .map(|c| c.community_id)
        };
        if next.is_some() && community(next) != community(self.loaded) {
            self.read_own_timeout(cx);
        }
        if let (Some(client), Some(old)) = (&self.slots.client, self.loaded) {
            client.messages().typing(old, false);
        }
        self.write_draft(cx);
        self.loaded = next;
        let draft = match (&self.slots.client, next) {
            (Some(client), Some(channel)) => loaded_draft(
                crate::screens::commands::with_memory(client, |m| m.take_reopen(here(channel))),
                || client.drafts().channel(channel),
            ),
            _ => String::new(),
        };
        self.mentions.reset();
        // Another conversation starts with an empty picker, as the web remounts its composer per target
        // (`<ComposerArea key={targetId}>`, Shell.tsx:1464): what was picked in the last one never runs here.
        let field = self.input.read(cx).focus_handle(cx);
        crate::screens::commands::reset_composer(window.window_handle().window_id(), &field, cx);
        // The stored draft is the new baseline of the preview paste check, not a paste.
        self.previews.sync(&draft);
        self.input
            .update(cx, |s, cx| s.set_value(draft, window, cx));
    }

    /// Task 30 (CommandHost.tsx:293-296): a command run from this field whose answer was uncertain comes back into it, so
    /// the picker opens on the same draft and a resend is the same request. The draft the window was handed
    /// (`commands::reopen`) is taken first, else the one the command memory keeps for this conversation (an answer that
    /// landed off the window's thread). Only this composer's own client's drafts: one left for another session is dropped.
    fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(channel) = self.loaded else {
            return;
        };
        let wid = window.window_handle().window_id();
        let serial = self.slots.client.as_ref().map(|c| c.serial());
        let handed = crate::screens::commands::take_reopen(wid, serial, here(channel), cx);
        let text = handed.or_else(|| {
            self.slots.client.as_ref().and_then(|client| {
                crate::screens::commands::with_memory(client, |m| m.take_reopen(here(channel)))
            })
        });
        if let Some(text) = text {
            self.put_text(&text, window, cx);
        }
    }

    fn on_input_event(
        &mut self,
        input: &Entity<TextareaState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                self.mentions.typed();
                // A custom emoji the picker typed in: remembered, so its `:name:` is sent as the right token.
                let field = input.read(cx).focus_handle(cx);
                let picked =
                    shortcodes::take_picker_inserts(window.window_handle().window_id(), &field, cx);
                let slots = self.slots.clone();
                self.mentions
                    .after_change(input, &slots, picked, window, cx);
                // Task 20's `/` list reads the draft the composer reports.
                let draft = input.read(cx).value().to_string();
                let focus = input.read(cx).focus_handle(cx);
                crate::screens::commands::set_composer(
                    window.window_handle().window_id(),
                    &focus,
                    cx,
                );
                crate::screens::commands::draft_changed(
                    window.window_handle().window_id(),
                    &draft,
                    cx,
                );
                let empty = draft.trim().is_empty();
                if let (Some(client), Some(channel)) = (&self.slots.client, self.loaded) {
                    // Someone writing signals typing (at most every 3 s); an emptied field stops it.
                    client.messages().typing(channel, !empty);
                }
                self.save = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
                    cx.background_executor().timer(DRAFT_DELAY).await;
                    let _ = this.update(cx, |this, cx| this.write_draft(cx));
                }));
                self.draft_changed_for_previews(&draft, cx);
                cx.notify();
            }
            InputEvent::PressEnter { shift: false, .. } => {
                let composing = input
                    .update(cx, |s, cx| s.marked_text_range(window, cx))
                    .is_some();
                if composing {
                    return;
                }
                if let Some(option) = self.mentions.chosen(&self.open_options(cx)) {
                    self.mentions.insert(&option, &self.input, window, cx);
                    return;
                }
                self.send(window, cx);
            }
            _ => {}
        }
    }

    /// The draft changed: its links are asked for a card once it holds still for `SETTLE`, at once after a paste.
    fn draft_changed_for_previews(&mut self, draft: &str, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        if self.previews.is_paste(draft) {
            self.previews.settle_with(None);
            cx.spawn(async move |_, cx| {
                let _ = this.update(cx, |this, cx| this.analyse_previews(cx));
            })
            .detach();
            return;
        }
        let task = cx.spawn(async move |_, cx| {
            cx.background_executor().timer(previews::SETTLE).await;
            let _ = this.update(cx, |this, cx| this.analyse_previews(cx));
        });
        self.previews.settle_with(Some(task));
    }

    /// Asks the preview source for the links the draft holds now (nothing for a Bot command or with previews off).
    fn analyse_previews(&mut self, cx: &mut Context<Self>) {
        let draft = self.input.read(cx).value().to_string();
        let source = if draft.starts_with('/') {
            None
        } else {
            previews::source_for(self.slots.client.as_ref())
        };
        let this = cx.weak_entity();
        self.previews.analyse(&draft, source, this, cx);
        cx.notify();
    }

    /// The x of a draft card: the card goes and the removal is read out. When the keyboard was in that card, it
    /// moves to the next card's x, or to the field.
    fn drop_preview(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let had_focus = self.previews.card_focused(url, window);
        let next = self.previews.drop_card(url);
        dilla_desktop_ui::a11y::announce(t("previews.dismissed"), window, cx);
        if had_focus {
            next.unwrap_or_else(|| self.input.read(cx).focus_handle(cx))
                .focus(window, cx);
        }
        cx.notify();
    }

    /// The mention list's lines for the field now: empty when it is closed.
    fn open_options(&self, cx: &gpui::App) -> Vec<MentionOption> {
        if self.blocked().is_some() {
            return Vec::new();
        }
        self.mentions.options(&self.input, &self.slots, cx)
    }

    /// Sets the field's text and, when asked, the caret (in characters).
    fn set_text(
        &mut self,
        text: &str,
        caret: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.previews.sync(text);
        set_input_text(&self.input, text, caret, window, cx);
        // A draft set from outside holds no pick.
        self.mentions.picks.sync(text);
        self.mentions.chars = text.chars().count();
    }

    /// Why nothing can be sent from here (a channel's or a DM's): Send, Enter, the code tool and the mention list are off
    /// and the paused line says why.
    fn blocked(&self) -> Option<Blocked> {
        composing::blocked_in(
            &self.slots.state,
            self.slots.channel?,
            self.slots.clock.now(),
        )
    }

    /// Files are posted only once the instance has confirmed the lists: until then Send is off with a file in the tray, and
    /// text and files stay where they are.
    fn files_wait(&self) -> bool {
        let state = &self.slots.state;
        self.slots
            .channel
            .is_some_and(|c| state.waits_for_the_lists(c))
    }

    /// Shell.tsx's advisory read of the viewer's own timeout, when the composer comes to a community (the instance
    /// enforces it; a failed read blocks nothing). The answer lands in `people.timeouts`, which [`Self::blocked`] reads.
    fn read_own_timeout(&self, cx: &mut Context<Self>) {
        let (Some(client), Some(channel)) = (&self.slots.client, self.channel()) else {
            return;
        };
        let (Some(me), community) = (self.slots.state.account.user_id, channel.community_id) else {
            return;
        };
        let job = client
            .moderation()
            .run(move |m| async move { m.timeout_of(community, me).await });
        cx.spawn(async move |_, _| {
            let _ = job.await;
        })
        .detach();
    }

    /// What the draft is posted as: names encoded back to their tokens (the web's `encodeMentions`).
    fn encoded(&self, raw: &str) -> String {
        encode_for(&self.slots, raw, &self.mentions.picks)
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Only the chips this composer owns are its own: another composer's (the thread's) are never sent from here.
        let field = self.input.read(cx).focus_handle(cx);
        // w2 I-B1: a member chip naming nobody (a display name typed, no member picked) runs nothing; its list shows.
        if crate::screens::commands::chips::hold_unnamed_member(
            &self.slots,
            &field,
            window.window_handle().window_id(),
            cx,
        ) {
            window.refresh();
            return;
        }
        // Task 28 follow-up 14: with a command picked, the chips' typed form is what is sent.
        let chips = crate::screens::commands::chips::draft(
            &self.slots,
            &field,
            window.window_handle().window_id(),
            cx,
        );
        let chipped = chips.is_some();
        let raw = chips.unwrap_or_else(|| self.input.read(cx).value().to_string());
        let typed = raw.clone();
        if self.blocked().is_some() {
            return;
        }
        // ComposerArea.tsx `send`: files alone may be sent; nothing typed and no files sends nothing.
        let channel = self.slots.channel;
        let client = self.slots.client.clone();
        let files = match (&client, channel) {
            (Some(k), Some(c)) => crate::screens::attachments::ui::has_files(k, c, cx),
            _ => false,
        };
        if raw.trim().is_empty() && !files {
            return;
        }
        if files && self.files_wait() {
            return;
        }
        // Task 20: a draft is the bot area's to decide first: posted (`//x` as `/x`, a built-in's text), answered
        // privately on this device, or kept (a command still lacking its arguments). A plain text with files goes as it is.
        let raw = if !bot_area_first(&raw, files, chipped) {
            raw
        } else {
            match crate::screens::commands::on_send_in(
                &self.slots,
                None,
                Some(&field),
                &raw,
                &|t| self.encoded(t),
                window.window_handle().window_id(),
                cx,
            ) {
                crate::screens::commands::SendDecision::Post(text) => text,
                crate::screens::commands::SendDecision::Handled => {
                    self.clear_sent(window, cx);
                    self.write_draft(cx);
                    cx.notify();
                    return;
                }
                crate::screens::commands::SendDecision::Keep => return,
            }
        };
        let posted = self.encoded(&composing::outgoing(&raw));
        // Over the budget the text stays in the field; the counter already says by how much.
        if posted.len() > MAX_LEN {
            return;
        }
        // The tray's files go with the post (Task 12); while one is not ready, nothing is sent and the text stays.
        let attachments = match channel {
            Some(c) if files => match client
                .as_deref()
                .map(|k| crate::screens::attachments::ui::take_for_send(k, c, cx))
                .unwrap_or(Ok(Vec::new()))
            {
                Ok(d) => d,
                Err(text) => {
                    dilla_desktop_ui::components::toast::show_error_toast_in(
                        Some(window.window_handle().window_id()),
                        text,
                        cx,
                    );
                    return;
                }
            },
            _ => Vec::new(),
        };
        if raw.trim().is_empty() && attachments.is_empty() {
            return;
        }
        // The cards ready now go with a plain post (never waited for, none for a post with files: the web's rule is one
        // envelope kind per post); the shell's send takes them.
        let ready = match previews::source_for(self.slots.client.as_ref()) {
            // With the setting turned off since the card was made, nothing goes, whatever was ready.
            Some(source) if attachments.is_empty() && source.enabled() => {
                self.previews.for_send(&posted, &source.own_host())
            }
            _ => Vec::new(),
        };
        previews::stash_sent(window.window_handle().window_id(), ready);
        self.previews.clear();
        self.clear_sent(window, cx);
        cx.emit(Sent {
            posted,
            files: attachments,
            typed,
        });
        cx.notify();
    }

    /// The draft went (posted, or answered privately): the field empties and typing stops. A post's stored draft goes with
    /// the write that keeps the post (`Messages::hold`), so that the disk always has one of the two.
    fn clear_sent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |s, cx| s.set_value("", window, cx));
        self.mentions.dismissed = None;
        self.mentions.picks.sync("");
        if let (Some(client), Some(channel)) = (&self.slots.client, self.loaded) {
            client.messages().typing(channel, false);
        }
        self.save = None;
    }

    /// The keys the textarea would take itself, offered to the mention list and the edit shortcut first.
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        if k.modifiers.alt || k.modifiers.control || k.modifiers.platform {
            return;
        }
        // Escape is a plain key; the arrows and Tab are bound to actions, which the textarea and the app take before a
        // key listener sees them, so they come through `capture_action` below.
        if k.key == "escape" && !self.nav("escape", window, cx) {
            // ComposerArea.tsx: with no mention list open, Escape cancels the reply the composer is aimed at (11).
            let slots = self.slots.clone();
            if crate::screens::threads::cancel_reply(&slots, cx) {
                cx.stop_propagation();
                cx.notify();
            }
        }
    }

    /// One navigation key offered to the mention list and the edit shortcut first; true when it was used (the caller
    /// stops the key there).
    fn nav(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let options = self.open_options(cx);
        if !options.is_empty() {
            if !self.mentions.nav(key, &options, &self.input, window, cx) {
                return false;
            }
            cx.notify();
            return true;
        }
        // Up in an empty field edits the newest own message.
        if key == "up" && self.input.read(cx).value().is_empty() && self.blocked().is_none() {
            let target = self
                .slots
                .channel
                .and_then(|c| self.slots.state.timelines.get(&c))
                .and_then(|tl| {
                    composing::edit_target(&tl.items, self.slots.state.account.user_id).cloned()
                });
            if let (Some(item), Some(h)) = (target, ui::handle(window, cx)) {
                let slots = self.slots.clone();
                h.update(cx, |ui, cx| ui.begin_edit(&slots, &item, window, cx));
                return true;
            }
        }
        false
    }

    /// The box's top strip (Composer.css `__sweep`, `opacity: 0` with `transition: opacity var(--duration-turn)`): while
    /// someone types it fades in and slides; when they stop it fades out at rest for the length of the transition, then
    /// goes. An idle strip is empty and schedules nothing.
    fn sweep_strip(&mut self, typing: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        use dilla_desktop_ui::motion;
        let turn = dilla_desktop_ui::tokens::motion::TURN;
        if typing {
            self.sweep_on = true;
            self.sweep_out = None;
            return motion::transition_in(
                div().w_full().child(motion::sweep("composer-sweep", cx)),
                "composer-sweep-in",
                turn,
                cx,
            );
        }
        if std::mem::take(&mut self.sweep_on) && !cx.reduce_motion() {
            self.sweep_out = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
                cx.background_executor().timer(turn).await;
                let _ = this.update(cx, |this, cx| {
                    this.sweep_out = None;
                    cx.notify();
                });
            }));
        }
        if self.sweep_out.is_some() {
            motion::transition_out(
                div().w_full().child(motion::sweep_still()),
                "composer-sweep-out",
                turn,
                cx,
            )
        } else {
            div().h(len(2.)).into_any_element()
        }
    }

    /// Re-draws once a second while slow mode counts down.
    fn arm_tick(&mut self, waiting: bool, cx: &mut Context<Self>) {
        if !waiting {
            self.tick = None;
            return;
        }
        if self.tick.is_none() {
            self.tick = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    if this
                        .update(cx, |this, cx| {
                            cx.notify();
                            this.tick.is_none()
                        })
                        .unwrap_or(true)
                    {
                        break;
                    }
                }
            }));
        }
    }
}

/// The field's accessible name (`shell.composer.label`, "message #general"): the target is the channel's `#name` or the
/// DM's `@name`, put where the web's `#{channel}` is.
/// The conversation of `channel`'s composer (its own log; a thread has a composer of its own).
fn here(channel: ChannelId) -> dilla_client::state::bot::Conversation {
    dilla_client::state::bot::Conversation {
        channel,
        thread: None,
    }
}

/// The draft a composer loads for a channel (Task 30, CommandHost.tsx:123-129: an active row restores its text): the
/// draft of an uncertain command to reopen wins over the one that is kept.
fn loaded_draft(reopen: Option<String>, stored: impl FnOnce() -> String) -> String {
    reopen.unwrap_or_else(stored)
}

fn composer_label(target: &str) -> String {
    t("shell.composer.label").replace("#{channel}", target)
}

/// A 26x24 tool button of the foot with a 14px icon.
fn tool(icon: IconName) -> impl IntoElement {
    div()
        .w(len(26.))
        .h(len(24.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(radius::SM)
        .child(Icon::new(icon).size(len(14.)).color(color::FG_3))
}

/// The mention list's width in a host `host` px wide: 340px, less what the host leaves (never under 1px).
pub(crate) fn mention_list_width(host: f32) -> f32 {
    host.clamp(1.0, 340.0)
}

/// The mention list over the box (MentionList.css): 340px (less the 32px sides) wide, the members title, 34px lines, the
/// chosen one on `--surface-hi` with a 2px accent bar. `max_w` is the room the host gives it.
pub(crate) fn mention_list(
    options: &[MentionOption],
    active: usize,
    window: gpui::WindowId,
    slots: &SlotCx,
    max_w: f32,
    cx: &gpui::App,
) -> gpui::AnyElement {
    let mut list = div().flex().flex_col().px(len(4.)).pb(len(4.));
    for (n, o) in options.iter().enumerate() {
        let lead = if let Some(custom) = o.id.strip_prefix(&format!("{EMOJI_ID_PREFIX}c-")) {
            let picture = slots.community.and_then(|community| {
                crate::screens::emoji_images::resolver(window, &slots.state, community, cx)(
                    o.primary.trim_matches(':'),
                    custom,
                )
                .picture
            });
            div()
                .relative()
                .size(len(22.))
                .flex_none()
                .child(match picture {
                    Some(p) => crate::screens::emoji_images::inline(
                        &crate::screens::messages::markdown::EmojiRef {
                            id: [0; 16],
                            shown: String::new(),
                            picture: Some(p),
                            fallback: None,
                        },
                        0.0,
                        0.0,
                        22.0,
                        Some("emoji-list"),
                    ),
                    None => div()
                        .size(len(22.))
                        .rounded(radius::SM)
                        .bg(color::SURFACE_HI)
                        .into_any_element(),
                })
                .into_any_element()
        } else if o.id.starts_with(EMOJI_ID_PREFIX) {
            div()
                .size(len(22.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(dilla_desktop_ui::components::reactions::emoji_text(
                    o.insert.trim().to_owned(),
                    len(17.),
                ))
                .into_any_element()
        } else if o.id.starts_with(CHANNEL_ID_PREFIX) {
            div()
                .size(len(22.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(radius::ROW)
                .bg(color::HOVER)
                .child(Icon::new(IconName::Hash).size(len(14.)).color(color::FG_2))
                .into_any_element()
        } else if let Some(user) = o.id.strip_prefix("m-") {
            Avatar::new(
                SharedString::from(format!("mention-{user}")),
                o.primary.clone(),
            )
            .size(AvatarSize::Sug)
            .picture(
                dilla_client::features::server_admin::unhex_id(user).and_then(|id| {
                    crate::screens::avatars::user_picture(
                        window,
                        dilla_client::state::UserId(id),
                        dilla_client::features::avatars::FetchPriority::Visible,
                        cx,
                    )
                }),
            )
            .into_any_element()
        } else {
            div()
                .size(len(22.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(radius::ROW)
                .bg(color::HOVER)
                .child(
                    Icon::new(IconName::AtSign)
                        .size(len(14.))
                        .color(color::FG_2),
                )
                .into_any_element()
        };
        let mut row = div()
            .relative()
            .h(len(34.))
            .px(len(8.))
            .flex()
            .items_center()
            .gap(len(10.))
            .rounded(radius::MD)
            .child(lead)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(
                        line(
                            o.primary.clone(),
                            text::UI,
                            line_height(text::UI, 1.3),
                            color::FG,
                        )
                        .ellipsis(),
                    )
                    .children((!o.secondary.is_empty()).then(|| {
                        line(
                            o.secondary.clone(),
                            text::META,
                            line_height(text::META, 1.3),
                            color::FG_3,
                        )
                        .ellipsis()
                    })),
            );
        if n == active {
            row = row.bg(color::SURFACE_HI).child(
                div()
                    .absolute()
                    .left(len(0.))
                    .top(len(0.))
                    .w(len(2.))
                    .h_full()
                    .bg(color::ACCENT),
            );
        }
        list = list.child(row);
    }
    // MentionList.css: `box-shadow: var(--shadow-2)`; `d-modal` over `--duration-tab`.
    let panel = div()
        .id("composer-popup-list")
        .a11y(
            Role::ListBox,
            t(if is_channel_list(options) {
                "shell.composer.channels"
            } else if is_emoji_list(options) {
                "emoji.suggestions"
            } else {
                "shell.composer.mentions"
            }),
        )
        .w(len(mention_list_width(max_w)))
        .overflow_hidden()
        .bg(color::SURFACE_2)
        .border_1()
        .border_color(color::LINE_STRONG)
        .rounded(radius::XL)
        .shadow(dilla_desktop_ui::metrics::shadow_2())
        .child(
            div().px(len(12.)).pt(len(8.)).pb(len(6.)).child(
                line(
                    t(if is_channel_list(options) {
                        "shell.composer.channelsTitle"
                    } else if is_emoji_list(options) {
                        "emoji.suggestions"
                    } else {
                        "shell.composer.mentionsTitle"
                    })
                    .to_uppercase(),
                    text::MICRO,
                    dilla_desktop_ui::text::root_line_height(text::MICRO),
                    color::FG_3,
                )
                .weight(font::WEIGHT_LABEL)
                .tracking(LABEL_TRACKING_WIDE),
            ),
        )
        .child(list);
    dilla_desktop_ui::motion::modal_in(
        panel,
        "mention-list-enter",
        dilla_desktop_ui::tokens::motion::TAB,
        cx,
    )
}

/// Composer.css `.d-composer__box:focus-within`: `box-shadow: 0 0 0 3px var(--accent-soft)`.
const FOCUS_RING_SPREAD: f32 = 3.0;
/// The composer area's side padding: the box, the mention list and the command popups all start this far in.
const AREA_PAD_X: f32 = 16.0;

/// The paused line under the box: why nothing can be sent (`name` is the channel's, for the read-only line).
fn paused_line(blocked: Blocked, name: &str, clock: crate::screens::shell::Clock) -> String {
    match blocked {
        Blocked::CannotSend => tf("chperm.cannotSend", &[("name", name)]),
        Blocked::ReadOnly => tf("announce.readOnly", &[("name", name)]),
        Blocked::TimedOut(expires) => tf(
            "shell.composer.timedOut",
            &[("time", &crate::screens::threads::time_of(expires, clock))],
        ),
        Blocked::Trust(key) => t(key).to_owned(),
        Blocked::Deleted => t("shell.composer.accountDeleted").to_owned(),
    }
}

/// What an empty field says.
fn placeholder(blocked: Option<Blocked>, target: &str) -> String {
    match blocked {
        Some(Blocked::Deleted) => t("shell.composer.accountDeleted").to_owned(),
        _ => format!("Message {target}"),
    }
}

/// A stored post of the account of `state`, sent from this device at `ts`.
#[cfg(test)]
pub(crate) fn own_post(
    state: &dilla_client::state::AppState,
    ts: u64,
) -> dilla_client::state::TimelineItem {
    dilla_client::state::TimelineItem {
        provenance: Default::default(),
        previews: Vec::new(),
        key: "s1".into(),
        state: dilla_client::state::TimelineItemState::Ok,
        reason: String::new(),
        sender_user: state.account.user_id,
        sender_device: None,
        own: true,
        bot: false,
        ts,
        body: "x".into(),
        msg_id: Some(dilla_client::state::MessageId([1; 16])),
        seq: Some(1),
        edited: false,
        reply: None,
        reactions: Vec::new(),
        pinned: false,
        attachments: Vec::new(),
        mention: false,
        actions: Vec::new(),
    }
}

/// Whether "send ↵" is the lit one (Composer.tsx `empty`: `value.trim() === ''` dims it). The picked command's chips hand the
/// composer an empty draft (CommandPicker.tsx `PickerFrame.draft`: `'' with chips: send dims as in the prototype`), so with
/// chips the button is dim whatever the fields hold; Enter runs the command. A tray with a card lets a blank draft send
/// (ComposerArea.tsx `canSendEmpty={tray.length > 0}`).
fn send_is_lit(draft: &str, chips: bool, tray: bool, blocked: bool) -> bool {
    !chips && (tray || !draft.trim().is_empty()) && !blocked
}

impl Composer {
    /// Composer.css `.d-composer__box:focus-within`: the focus is on something inside the box (the field, a tool, send). A
    /// press on the box's own blank area makes GPUI focus the box's tracked handle itself, which is no control: on the web the
    /// same press blurs the textarea and the ring drops, so the bare box does not light it.
    fn ring_lit(&self, window: &Window, cx: &gpui::App) -> bool {
        self.box_focus.contains_focused(window, cx) && !self.box_focus.is_focused(window)
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wid = window.window_handle().window_id();
        // Seasonal effects: what this view's last draw left as ledges goes; the box below leaves its own anew.
        dilla_desktop_ui::ledge::begin(window, cx);
        self.switch_channel(window, cx);
        self.reopen(window, cx);
        self.take_back(window, cx);
        // ComposerArea.tsx: a reply started (the toolbar's Reply) puts the keyboard in the field.
        let reply = crate::screens::threads::replying_of(&self.slots, cx)
            .filter(|r| Some(r.channel) == self.slots.channel)
            .map(|r| r.msg_id);
        if reply != self.reply_seen {
            if reply.is_some() {
                let field = self.input.read(cx).focus_handle(cx);
                window.focus(&field, cx);
            }
            self.reply_seen = reply;
        }
        let value = self.input.read(cx).value();
        let empty = value.is_empty();
        let ctx = self.slots.clone();
        // ComposerArea.tsx `top`: the reply bar, then the attachment tray, both above the box.
        let told = slots::composer_told(&ctx, window, cx);
        let reply_bar = slots::composer_reply_bar(&ctx, window, cx);
        let tray = slots::composer_tray(&ctx, window, cx);
        let draft_cards = {
            let me = cx.weak_entity();
            let enabled =
                previews::source_for(self.slots.client.as_ref()).is_some_and(|s| s.enabled());
            self.previews.cards(enabled, self.column, &|url| {
                let me = me.clone();
                std::rc::Rc::new(
                    move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut gpui::App| {
                        let _ = me.update(cx, |this, cx| this.drop_preview(&url, window, cx));
                    },
                )
            })
        };
        let leading = slots::composer_leading(&ctx, window, cx);
        let field_focus = self.input.read(cx).focus_handle(cx);
        let buttons = slots::composer_buttons(&ctx, &field_focus, window, cx);
        let popup = slots::composer_popup(&ctx, &field_focus, window, cx);
        // A picked command's chips in place of the field (Task 20's hook, Task 28 follow-up 14).
        let (chips_bar, chips) = match slots::composer_chips(&ctx, &field_focus, window, cx) {
            Some(v) => (Some(v.bar), Some(v.row)),
            None => (None, None),
        };
        let now_ms = ctx.clock.now() * 1000;
        let now_ms = match ctx.clock {
            crate::screens::shell::Clock::Local => std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0)),
            crate::screens::shell::Clock::Fixed { .. } => now_ms,
        };
        let blocked = self.blocked();
        // Slow mode (never for a read-only composer: its line says why nothing can be sent).
        let opened_s = *self.opened_s.get_or_insert(now_ms / 1000);
        let slow_wait = self.channel().filter(|_| blocked.is_none()).map(|c| {
            // A fixture's frozen clock is the instance's too.
            let ahead_s = match (ctx.clock, ctx.client.as_ref()) {
                (crate::screens::shell::Clock::Local, Some(client)) => {
                    client.messages().server_ahead_s()
                }
                _ => 0,
            };
            composing::slow_wait(&ctx.state, c, now_ms, opened_s, ahead_s)
        });
        let slow_wait = slow_wait.map(|s| s.hold(&mut self.slow_held));
        let waiting = slow_wait.is_some_and(|s| s.until_ms > now_ms);
        // A timeout lifts by itself at its expiry: the tick redraws until then (Shell.tsx's expiry timer).
        self.arm_tick(waiting || matches!(blocked, Some(Blocked::TimedOut(_))), cx);
        let typing_text = ctx
            .channel
            .and_then(|c| typing::text(&ctx.state, c, now_ms));
        let sweep = self.sweep_strip(typing_text.is_some(), cx);
        let options = self.open_options(cx);
        let active = self.mentions.shown(options.len());
        let unconfirmed = crate::screens::diagnostics::banner::sending_waits(&ctx, window, cx)
            .filter(|_| blocked.is_none());
        let mut said_in_field = false;
        let (placeholder, label) = if blocked == Some(Blocked::Trust(WAITING)) {
            // Nothing can be written here until this device is let back in: the empty field says so itself.
            said_in_field = empty && chips.is_none();
            let why = t(WAITING);
            let label = tf("shell.composer.unavailable", &[("why", why)]);
            (why.to_owned(), label)
        } else if let Some(node) = unconfirmed {
            (
                tf("nav.link.unconfirmedField", &[("node", &node)]),
                tf("nav.link.unconfirmedFieldLabel", &[("node", &node)]),
            )
        } else {
            (
                placeholder(blocked, &self.target),
                composer_label(&self.target),
            )
        };
        let off = blocked.is_some() || (tray.is_some() && self.files_wait());
        let sendable = send_is_lit(&value, chips.is_some(), tray.is_some(), off);
        let field = plain_field(
            PlainField {
                id: "composer",
                name: label.into(),
                placeholder: placeholder.into(),
                off: blocked.is_some(),
            },
            &self.input,
            cx,
        )
        .debug_selector(|| "composer-field".to_owned());
        let send = send_chip("composer-send", sendable)
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        let row = div()
            .flex()
            .items_center()
            .gap(len(8.))
            .pt(len(6.))
            .pr(len(6.))
            .pb(len(4.))
            .pl(len(12.))
            .child(
                line(
                    "›",
                    text::BASE,
                    dilla_desktop_ui::text::root_line_height(text::BASE),
                    color::ACCENT,
                )
                .weight(font::WEIGHT_DISPLAY),
            )
            .child(match chips {
                // The textarea stays in the tree, empty-sized: it keeps the focus and its Enter sends the chips.
                Some(chips) => div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .child(chips)
                    .child(div().w_0().h_0().overflow_hidden().child(field))
                    .into_any_element(),
                None => field.into_any_element(),
            })
            .child(send);
        let code = div()
            .id("composer-code")
            .a11y(Role::Button, t("shell.composer.code"))
            .tab_index(0)
            .rounded(radius::SM)
            .focus_visible(|s| s.shadow(dilla_desktop_ui::metrics::focus_ring()))
            .child(tool(IconName::CodeXml))
            .on_click(cx.listener(|this, _, window, cx| {
                if this.blocked().is_some() {
                    return;
                }
                let (text, caret) = composing::insert_code_fence(&this.input.read(cx).value());
                this.set_text(&text, Some(caret), window, cx);
            }));
        let mut foot = div()
            .flex()
            .items_center()
            .gap(len(2.))
            .px(len(6.))
            .pb(len(6.))
            // The other areas' buttons (12, 10): attach, then emoji, then the code tool (the web's order). Before the
            // flexible spacer, which absorbs the gap an empty slot adds.
            .child(buttons)
            .child(code)
            .child(div().flex_1());
        if let Some(who) = &typing_text {
            foot = foot.child(
                line(
                    who.clone(),
                    text::META,
                    dilla_desktop_ui::text::root_line_height(text::META),
                    color::ACCENT,
                )
                .ellipsis(),
            );
        }
        foot = foot.child(
            div().ml(len(10.)).child(
                line(
                    t("shell.composer.newLine"),
                    text::META,
                    dilla_desktop_ui::text::root_line_height(text::META),
                    color::FG_3,
                )
                .fallback(SYMBOL_FALLBACK),
            ),
        );
        // The notice above the box: the read-only line, or the wait and its queue.
        let notice: Option<String> = match (blocked, slow_wait) {
            (Some(_), _) => None,
            (None, Some(s)) if s.until_ms > now_ms => {
                let mut text = tf(
                    "slow.wait",
                    &[(
                        "time",
                        &slow::format_wait(i64::try_from(s.until_ms - now_ms).unwrap_or(0)),
                    )],
                );
                if s.queued {
                    text.push(' ');
                    text.push_str(t("slow.queued"));
                }
                Some(text)
            }
            _ => None,
        };
        let name = self.channel().map(|c| c.name.clone()).unwrap_or_default();
        // An empty field says itself that the account was deleted.
        let reason = blocked
            .filter(|_| !said_in_field)
            .filter(|b| *b != Blocked::Deleted || !value.is_empty())
            .map(|b| paused_line(b, &name, ctx.clock));
        // The budget used is worked out when the text changes (compared in place, no copy), not on every draw.
        if self.used_for != value {
            self.used = if value.contains('@') {
                self.encoded(&value).len()
            } else {
                value.len()
            };
            self.used_for = value.clone();
        }
        let used = self.used as i64;
        let remaining = MAX_LEN as i64 - used;
        // Composer.css: the box takes the accent border and a 3px accent-soft ring while the focus is anywhere in it; a
        // reply bar above it squares its top corners off.
        let focused = self.ring_lit(window, cx);
        let box_ = div()
            .debug_selector(|| "composer-box".to_owned())
            .track_focus(&self.box_focus)
            .w_full()
            .bg(color::SURFACE)
            .border_1()
            .border_color(if focused {
                color::ACCENT
            } else {
                color::HAIRLINE_2
            })
            .when(focused, |d| {
                d.shadow(dilla_desktop_ui::metrics::spread_ring(
                    color::ACCENT_SOFT,
                    FOCUS_RING_SPREAD,
                ))
            })
            .rounded(radius::LG)
            .when(reply_bar.is_some(), |d| d.rounded_t_none())
            .flex()
            .flex_col()
            // The 2px sweep (Composer.css `__sweep`): it slides only while someone else types, and an idle strip is
            // empty and schedules no frames.
            .child(sweep)
            // What an area puts over the field (9): no gap, so an empty slot takes no height.
            .child(leading)
            .child(row)
            .child(foot)
            // Seasonal effects: the box's top edge is a ledge. A reply bar above it squares the box's top corners
            // (`rounded_t_none` above), so the ledge is square then, as drawn (the plan's `LG` is the bar-less box).
            .child(dilla_desktop_ui::ledge::ledge(
                dilla_desktop_ui::ledge::LedgeKind::Composer,
                dilla_desktop_ui::ledge::LedgeShape::Rounded(if reply_bar.is_some() {
                    gpui::Pixels::ZERO
                } else {
                    radius::LG
                }),
                gpui::px(LEDGE_ROOM),
                0,
            ));
        let width = f32::from(window.viewport_size().width);
        div()
            // The textarea propagates a plain Enter so its owner can send; swallowing it here stops GPUI from then also
            // typing the key's "\n" into the draft.
            .on_action(cx.listener(|_, _: &Enter, _, _| {}))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.on_key(event, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                if this.nav("up", window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                if this.nav("down", window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &FocusNext, window, cx| {
                if this.nav("tab", window, cx) {
                    cx.stop_propagation();
                }
            }))
            .debug_selector(|| "composer-area".to_owned())
            .relative()
            .w_full()
            .bg(color::BG)
            .px(len(AREA_PAD_X))
            .pb(len(14.))
            // Notices stand above this box.
            .child(dilla_desktop_ui::components::toast::notice_column(
                gpui::Focusable::focus_handle(self, cx),
            ))
            // Measures the column: a card's lines are cut when it is built, so its width is needed a frame early.
            .child(column_probe(cx.weak_entity(), self.column))
            // ComposerArea.tsx `top`: the command's bar, then the reply bar and the tray.
            .children(told)
            .children(chips_bar)
            .children(reply_bar)
            .children(tray.map(|t| div().debug_selector(|| "composer-tray".to_owned()).child(t)))
            .children(draft_cards.map(|cards| {
                div()
                    .debug_selector(|| "composer-previews".to_owned())
                    .mb(len(6.))
                    .child(cards)
            }))
            // Composer.tsx: the notice comes after `top`, just above the box (Composer.css `d-composer__notice`).
            .children(notice.map(|n| {
                div()
                    .debug_selector(|| "composer-notice".to_owned())
                    .mb(len(4.))
                    .children(paragraph(
                        &n,
                        text::SM,
                        dilla_desktop_ui::text::root_line_height(text::SM),
                        color::FG_2,
                        (width - 2.0 * AREA_PAD_X).max(1.0),
                    ))
            }))
            .child(
                // The box's outer edge (its border included), which the popups above it line up with.
                div()
                    .relative()
                    .w_full()
                    .child(box_)
                    .child(crate::screens::messages::probe("composer-box-edge")),
            )
            .children(reason.map(|r| {
                div()
                    .debug_selector(|| "composer-paused".to_owned())
                    .mt(len(4.))
                    .children(paragraph(
                        &r,
                        text::SM,
                        dilla_desktop_ui::text::root_line_height(text::SM),
                        color::FG_2,
                        (width - 2.0 * AREA_PAD_X).max(1.0),
                    ))
            }))
            .children(composing::counter_visible(remaining).then(|| {
                let label = if remaining < 0 {
                    tf("shell.composer.over", &[("n", &(-remaining).to_string())])
                } else {
                    tf("shell.composer.remaining", &[("n", &remaining.to_string())])
                };
                div().mt(len(4.)).flex().justify_end().child(line(
                    label,
                    text::XS,
                    dilla_desktop_ui::text::root_line_height(text::XS),
                    if remaining < 0 {
                        color::DANGER
                    } else {
                        color::FG_3
                    },
                ))
            }))
            // The mention list and the command picker (20) open over the composer, drawn deferred at a menu's priority:
            // over a DM call box's pictures, which the window's video layer draws over the shell (smooth video round 3).
            .children((!options.is_empty()).then(|| {
                gpui::deferred(
                    div()
                        .absolute()
                        .left(len(AREA_PAD_X))
                        .bottom_full()
                        .mb(len(6.))
                        .child(mention_list(
                            &options,
                            active,
                            wid,
                            &self.slots,
                            width - 2.0 * AREA_PAD_X,
                            cx,
                        ))
                        .child(crate::screens::messages::probe(list_probe(&options))),
                )
                .with_priority(crate::screens::voice::menu::layer::MENU)
            }))
            .children(popup.map(|popup| {
                // Anchored to the composer box's side edges (the area's side padding in). Vertically it sits above the area's
                // top, so a reply bar, tray or notice showing stays uncovered: intended.
                gpui::deferred(
                    div()
                        .absolute()
                        .left(len(AREA_PAD_X))
                        .right(len(AREA_PAD_X))
                        .bottom_full()
                        .child(popup),
                )
                .with_priority(crate::screens::voice::menu::layer::MENU)
            }))
    }
}

/// Whether a send goes through the bot area ([`crate::screens::commands::on_send_in`]) before it is posted.
/// ComposerArea.tsx `send` routes any draft that starts with `/` (`//x` included, which it posts as `/x`) to the command
/// host whatever the tray holds; a picked command (chips) does too. Only a plain text with files skips it.
fn bot_area_first(raw: &str, files: bool, chipped: bool) -> bool {
    !files || chipped || raw.starts_with('/')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mention_list_width_fits_the_host() {
        assert_eq!(mention_list_width(200.0), 200.0);
        assert_eq!(mention_list_width(800.0), 340.0);
        assert_eq!(mention_list_width(0.0), 1.0);
    }

    #[test]
    fn characters_and_bytes_convert_both_ways() {
        let s = "aé🎉b";
        assert_eq!(byte_of_char(s, 0), 0);
        assert_eq!(byte_of_char(s, 2), 3);
        assert_eq!(byte_of_char(s, 3), 7);
        assert_eq!(byte_of_char(s, 99), s.len());
        assert_eq!(chars_of_byte(s, 7), 3);
        assert_eq!(chars_of_byte(s, 99), 4);
    }

    /// Composer.css `.d-composer__box:focus-within`: a 3px `--accent-soft` ring outside the box, no blur.
    #[test]
    fn the_focused_box_has_a_three_px_accent_soft_ring() {
        let ring = dilla_desktop_ui::metrics::spread_ring(color::ACCENT_SOFT, FOCUS_RING_SPREAD);
        assert_eq!(ring.len(), 1);
        assert_eq!(f32::from(ring[0].spread_radius), 3.0);
        assert_eq!(f32::from(ring[0].blur_radius), 0.0);
        assert_eq!(ring[0].color, color::ACCENT_SOFT);
        assert!(!ring[0].inset);
    }

    /// Composer.css `.d-composer__box:focus-within`: the ring holds while the focus is on a tool of the box, not only on
    /// the field (Tab from the field reaches the foot's tools).
    #[gpui::test]
    fn the_box_has_the_focus_while_it_is_on_a_tool_of_the_foot(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let (composer, vcx) = cx.add_window_view(Composer::new);
        let draw = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        };
        draw(vcx);
        let (field, boxed) = composer.read_with(vcx, |c, cx| {
            (c.input.read(cx).focus_handle(cx), c.box_focus.clone())
        });
        vcx.update(|window, cx| {
            assert!(!boxed.contains_focused(window, cx), "nothing focused yet");
            window.focus(&field, cx);
        });
        draw(vcx);
        vcx.update(|window, cx| {
            assert!(
                boxed.contains_focused(window, cx),
                "the field is in the box"
            );
            window.focus_next(cx);
        });
        draw(vcx);
        vcx.update(|window, cx| {
            assert!(!field.is_focused(window), "the focus moved on to a tool");
            assert!(
                boxed.contains_focused(window, cx),
                "a tool is in the box too"
            );
        });
    }

    /// A focused composer paints its caret: 1px wide, a line high, in the text colour (not the Light theme's near-black).
    #[gpui::test]
    fn a_focused_composer_paints_a_light_caret(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let (composer, vcx) = cx.add_window_view(Composer::new);
        let draw = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        };
        draw(vcx);
        let field = composer.read_with(vcx, |c, cx| c.input.read(cx).focus_handle(cx));
        vcx.update(|window, cx| {
            window.activate_window();
            window.focus(&field, cx);
        });
        draw(vcx);
        draw(vcx);
        // A caret is 1 logical px wide and a text line high (the font's line box, a little under the 20px slot).
        let carets: Vec<_> = vcx.update(|window, _| {
            let scale = window.scale_factor();
            window
                .painted_quads()
                .into_iter()
                .filter(|q| {
                    let (w, h) = (
                        q.bounds.size.width.0 / scale,
                        q.bounds.size.height.0 / scale,
                    );
                    (w - 1.0).abs() < 0.01 && h > FIELD_LINE * 0.6 && h <= FIELD_LINE
                })
                .collect()
        });
        assert!(
            carets
                .iter()
                .any(|q| q.background.as_solid() == Some(color::FG)),
            "no 1px caret in the text colour; 1px quads were {:?}",
            carets
                .iter()
                .map(|q| q.background.as_solid())
                .collect::<Vec<_>>()
        );
    }

    /// The web's `:focus-within` follows real focus: a press on the box's blank area (GPUI focuses the tracked box itself)
    /// leaves the ring off, as the web's press blurs the textarea.
    #[gpui::test]
    fn the_bare_box_does_not_light_the_ring(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let (composer, vcx) = cx.add_window_view(Composer::new);
        let draw = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        };
        draw(vcx);
        let (field, boxed) = composer.read_with(vcx, |c, cx| {
            (c.input.read(cx).focus_handle(cx), c.box_focus.clone())
        });
        let lit = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| composer.read(cx).ring_lit(window, cx))
        };
        vcx.update(|window, cx| window.focus(&field, cx));
        draw(vcx);
        assert!(lit(vcx), "the field holds the focus");
        vcx.update(|window, cx| window.focus(&boxed, cx));
        draw(vcx);
        assert!(!lit(vcx), "the box itself is no control");
    }

    /// ComposerArea.tsx `top`: the attachment tray is over the composer's box, outside it, as the reply bar is.
    #[gpui::test]
    fn the_attachment_tray_is_over_the_box_not_in_it(cx: &mut gpui::TestAppContext) {
        use dilla_client::state::AppState;
        use dilla_client::state::attachments::{TrayItem, TrayPhase};
        cx.update(crate::install);
        let a = ChannelId([1; 16]);
        let mut state = AppState::default();
        state.attachments.trays.insert(
            a,
            vec![TrayItem {
                id: "t1".into(),
                name: "loot.txt".into(),
                size: 39,
                mime: "text/plain".into(),
                image: false,
                phase: TrayPhase::Ready,
                reason: String::new(),
                cleaning: None,
            }],
        );
        let (composer, vcx) = cx.add_window_view(Composer::new);
        composer.update(vcx, |c, _| {
            c.set_slots(SlotCx {
                channel: Some(a),
                state: std::sync::Arc::new(state),
                ..SlotCx::default()
            });
        });
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let (tray, boxed) = (
            vcx.debug_bounds("composer-tray"),
            vcx.debug_bounds("composer-box"),
        );
        let (tray, boxed) = (tray.expect("the tray is drawn"), boxed.expect("the box"));
        assert!(
            tray.bottom() <= boxed.top(),
            "the tray ends above the box: {tray:?} {boxed:?}"
        );
    }

    /// B6: pictures that were not cleaned are told once, politely, when no file is being read any more, and block nothing:
    /// the tray's files light the send button as any other. A file taken away is no news; one added later is.
    #[gpui::test]
    fn a_file_that_was_not_cleaned_is_told_once_and_blocks_nothing(cx: &mut gpui::TestAppContext) {
        use dilla_client::state::AppState;
        use dilla_client::state::attachments::{Cleaning, TrayItem, TrayPhase};
        use dilla_desktop_ui::a11y::{
            announcement_seq, last_announcement, last_announcement_assertive,
        };
        cx.update(crate::install);
        let a = ChannelId([1; 16]);
        let with = |read: &[&str], reading: &[&str]| {
            let mut state = AppState::default();
            let file = |name: &&str, phase| TrayItem {
                id: (*name).into(),
                name: (*name).into(),
                size: 2048,
                mime: "application/octet-stream".into(),
                image: false,
                phase,
                reason: String::new(),
                cleaning: (phase == TrayPhase::Ready)
                    .then_some(Cleaning::NotCleaned { picture: false }),
            };
            let read = read.iter().map(|n| file(n, TrayPhase::Ready));
            let reading = reading.iter().map(|n| file(n, TrayPhase::Reading));
            state
                .attachments
                .trays
                .insert(a, read.chain(reading).collect());
            SlotCx {
                channel: Some(a),
                state: std::sync::Arc::new(state),
                ..SlotCx::default()
            }
        };
        let (composer, vcx) = cx.add_window_view(Composer::new);
        let mut heard = |read: &[&str], reading: &[&str]| {
            composer.update(vcx, |c, cx| {
                c.set_slots(with(read, reading));
                cx.notify();
            });
            for _ in 0..3 {
                vcx.update(|window, cx| window.draw(cx).clear(cx));
                vcx.run_until_parked();
            }
            vcx.update(|window, cx| {
                (
                    announcement_seq(window, cx),
                    last_announcement(window, cx).unwrap_or_default(),
                    last_announcement_assertive(window, cx),
                )
            })
        };
        let none = heard(&["route.pdf"], &[]);
        assert_eq!(none.0, None, "a document says nothing");
        assert_eq!(heard(&["a.heic"], &["b.mov"]).0, None, "one is being read");
        let both = heard(&["a.heic", "b.mov"], &[]);
        let line = "2 of these files: a.heic and b.mov.";
        assert!(both.1.contains(line), "{both:?}");
        assert_eq!(both.2, Some(false), "it interrupts nobody");
        assert_eq!(heard(&["a.heic", "b.mov"], &[]).0, both.0, "once");
        assert_eq!(heard(&["b.mov"], &[]).0, both.0, "one was taken away");
        let more = heard(&["b.mov", "c.heic"], &[]);
        assert_eq!(more.0, both.0.map(|n| n + 1), "one was added");
        assert!(send_is_lit("", false, true, false));
    }

    /// Ten cards in a low window scroll, and the line under them is cut: the box is still in it.
    #[gpui::test]
    fn ten_cards_leave_the_box_in_a_low_window(cx: &mut gpui::TestAppContext) {
        use dilla_client::state::AppState;
        use dilla_client::state::attachments::{Cleaning, TrayItem, TrayPhase};
        cx.update(crate::install);
        let a = ChannelId([1; 16]);
        let mut state = AppState::default();
        let files = (0..10).map(|n| TrayItem {
            id: n.to_string(),
            name: format!("{n}{}.mov", "long ".repeat(50)),
            size: 1,
            mime: "video/quicktime".into(),
            image: false,
            phase: TrayPhase::Ready,
            reason: String::new(),
            cleaning: Some(Cleaning::NotCleaned { picture: true }),
        });
        state.attachments.trays.insert(a, files.collect());
        let (composer, vcx) = cx.add_window_view(Composer::new);
        let low = gpui::size(480.0, 500.0).map(gpui::px);
        vcx.simulate_resize(low);
        composer.update(vcx, |c, cx| {
            c.set_slots(SlotCx {
                channel: Some(a),
                state: std::sync::Arc::new(state),
                ..SlotCx::default()
            });
            cx.notify();
        });
        for _ in 0..2 {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        }
        let tray = vcx.debug_bounds("composer-tray").expect("the tray");
        let boxed = vcx.debug_bounds("composer-box").expect("the box");
        assert!(tray.size.height <= low.height * 0.6, "{tray:?}");
        assert!(boxed.bottom() <= low.height, "{boxed:?}");
    }

    /// Files wait for the instance to confirm the lists, except in a direct message: until then Send is off with one in the
    /// tray, and a plain text goes as ever.
    #[gpui::test]
    fn send_is_off_with_files_until_the_lists_are_confirmed(cx: &mut gpui::TestAppContext) {
        use dilla_client::state::{AppState, Community, UserId};
        cx.update(crate::install);
        let a = ChannelId([1; 16]);
        let mut state = AppState::default();
        state.communities.push(Community {
            id: dilla_client::state::CommunityId([1; 16]),
            name: "Allotment".into(),
            owner: UserId([2; 16]),
            policy_version: 1,
        });
        let (composer, vcx) = cx.add_window_view(Composer::new);
        let waits = |vcx: &mut gpui::VisualTestContext, state: &AppState| {
            let slots = SlotCx {
                channel: Some(a),
                state: std::sync::Arc::new(state.clone()),
                ..SlotCx::default()
            };
            composer.update(vcx, |c, _| {
                c.set_slots(slots);
                c.files_wait()
            })
        };
        assert!(waits(vcx, &state));
        let mut dm = state.clone();
        dm.dms.list = Some(vec![dilla_client::state::dms::DmSummary {
            id: a,
            kind: 0,
            members: Vec::new(),
            deleted: Vec::new(),
            group: dilla_client::state::ChannelGroupState::Active,
        }]);
        assert!(!waits(vcx, &dm), "a direct message");
        state.communities_loaded = true;
        assert!(!waits(vcx, &state));
    }

    /// The log of `channel` holding `item` alone.
    fn log_of(
        channel: ChannelId,
        item: dilla_client::state::TimelineItem,
    ) -> dilla_client::state::Timeline {
        dilla_client::state::Timeline {
            channel_id: channel,
            group: dilla_client::state::ChannelGroupState::Active,
            items: vec![item],
            has_earlier: false,
        }
    }

    /// Composer.tsx: the slow-mode notice comes after `top` (the reply bar and the tray), just above the box.
    #[gpui::test]
    fn the_slow_mode_notice_is_under_the_tray_and_over_the_box(cx: &mut gpui::TestAppContext) {
        use dilla_client::state::attachments::{TrayItem, TrayPhase};
        cx.update(crate::install);
        let now = 1_000_000_u64;
        let (mut state, channel, _) = world(0, false);
        state.channels[0].slowmode = 30;
        // Sent from another of the person's devices: the server makes them wait on this one too.
        let mut sent = own_post(&state, now - 10);
        sent.own = false;
        state.timelines.insert(channel, log_of(channel, sent));
        state.attachments.trays.insert(
            channel,
            vec![TrayItem {
                id: "t1".into(),
                name: "loot.txt".into(),
                size: 39,
                mime: "text/plain".into(),
                image: false,
                phase: TrayPhase::Ready,
                reason: String::new(),
                cleaning: None,
            }],
        );
        let (composer, vcx) = cx.add_window_view(Composer::new);
        composer.update(vcx, |c, _| {
            c.opened_s = Some(now - 60);
            c.set_slots(SlotCx {
                channel: Some(channel),
                state: std::sync::Arc::new(state),
                clock: crate::screens::shell::Clock::Fixed { now, utc: true },
                ..SlotCx::default()
            });
        });
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let tray = vcx
            .debug_bounds("composer-tray")
            .expect("the tray is drawn");
        let notice = vcx
            .debug_bounds("composer-notice")
            .expect("the slow-mode notice is drawn");
        let boxed = vcx.debug_bounds("composer-box").expect("the box");
        assert!(
            tray.bottom() <= notice.top(),
            "the notice is under the tray: {tray:?} {notice:?}"
        );
        assert!(
            notice.bottom() <= boxed.top(),
            "the notice is over the box: {notice:?} {boxed:?}"
        );
    }

    /// Follow-up 2: slow mode's wait shows for the people the server makes wait (`postpolicy.go`, the resolved channel bits),
    /// and for nobody else.
    #[gpui::test]
    fn who_may_bypass_slow_mode_sees_no_countdown(cx: &mut gpui::TestAppContext) {
        use dilla_client::features::roles::perm;
        use dilla_client::state::roles::OverwriteSummary;
        cx.update(crate::install);
        let now = 1_000_000_u64;
        let (composer, vcx) = cx.add_window_view(Composer::new);
        // (who, owner, the role's allow, the channel's allow and deny for that role, waits)
        for (who, owner, role, (allow, deny), waits) in [
            ("the owner", true, 0, (0, 0), false),
            (
                "an administrator",
                false,
                perm::ADMINISTRATOR,
                (0, 0),
                false,
            ),
            ("a role's bit", false, perm::BYPASS_SLOWMODE, (0, 0), false),
            (
                "a channel allow",
                false,
                0,
                (perm::BYPASS_SLOWMODE, 0),
                false,
            ),
            (
                "a channel deny over the role",
                false,
                perm::BYPASS_SLOWMODE,
                (0, perm::BYPASS_SLOWMODE),
                true,
            ),
            ("an ordinary member", false, 0, (0, 0), true),
        ] {
            let (mut state, channel, _) = world(perm::SEND_MESSAGES, true);
            let community = state.channels[0].community_id;
            state.channels[0].slowmode = 30;
            if owner {
                state.communities[0].owner = state.account.user_id.unwrap();
            }
            let mods = state.roles.roles.get_mut(&community).unwrap();
            mods[1].allow = role;
            let mods = mods[1].id;
            state.members.get_mut(&community).unwrap()[0].role_ids = vec![mods];
            state.roles.overwrites.entry(community).or_default().insert(
                channel,
                vec![OverwriteSummary {
                    kind: 0,
                    target_id: mods,
                    allow,
                    deny,
                }],
            );
            let sent = own_post(&state, now - 10);
            state.timelines.insert(channel, log_of(channel, sent));
            composer.update(vcx, |c, cx| {
                c.opened_s = Some(now - 60);
                c.set_slots(SlotCx {
                    channel: Some(channel),
                    state: std::sync::Arc::new(state),
                    clock: crate::screens::shell::Clock::Fixed { now, utc: true },
                    ..SlotCx::default()
                });
                cx.notify();
            });
            vcx.run_until_parked();
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            assert_eq!(composer.read_with(vcx, |c, _| c.blocked()), None, "{who}");
            assert_eq!(
                vcx.debug_bounds("composer-notice").is_some(),
                waits,
                "{who}"
            );
        }
    }

    /// Follow-up 2: the wait is counted from the instance's time of the post by the instance's clock, and is never longer
    /// than the channel's slow mode, whatever this device's clock says.
    #[test]
    fn the_wait_is_counted_by_the_instances_clock() {
        let sent = 1_000_000_u64;
        let (mut state, channel, _) = world(0, false);
        state.channels[0].slowmode = 30;
        let post = own_post(&state, sent);
        state.timelines.insert(channel, log_of(channel, post));
        // What is left `after` seconds of real time since the post, in a composer opened `before` seconds before it.
        let left = |clock_off: i64, ahead_s: i64, after: u64, before: i64| {
            let here = (sent + after).saturating_add_signed(clock_off) * 1000;
            let opened = sent.saturating_add_signed(clock_off - before);
            let s = composing::slow_wait(&state, &state.channels[0], here, opened, ahead_s);
            s.until_ms.saturating_sub(here) / 1000
        };
        for off in [0, -60, 60] {
            assert_eq!(left(off, -off, 0, 5), 30, "just sent, clock {off}");
            assert_eq!(left(off, -off, 12, 5), 18, "clock {off}");
            assert_eq!(left(off, -off, 30, 5), 0, "over, clock {off}");
            assert_eq!(left(off, -off, 12, -5), 0, "an earlier post, clock {off}");
        }
        // Before the instance's clock is known, a slow one here shows no more than the interval.
        assert_eq!(left(-60, 0, 0, 5), 30);
    }

    /// Moderation Task 5: Up in the empty field opens the person's newest message, sent from another of their devices too.
    #[gpui::test]
    fn up_opens_the_message_my_other_device_sent(cx: &mut gpui::TestAppContext) {
        use crate::screens::messages::ui::ui_for_test;
        cx.update(crate::install);
        let (mut state, channel, _) = world(0, false);
        let mut sent = own_post(&state, 10);
        sent.own = false;
        state.timelines.insert(channel, log_of(channel, sent));
        let (composer, vcx) = cx.add_window_view(Composer::new);
        let ui = vcx.update(|window, cx| ui_for_test(window.window_handle().window_id(), cx));
        composer.update_in(vcx, |c, window, cx| {
            c.set_slots(SlotCx {
                channel: Some(channel),
                state: std::sync::Arc::new(state),
                ..SlotCx::default()
            });
            assert!(c.nav("up", window, cx), "Up is taken");
        });
        let open = ui.read_with(vcx, |u, _| u.editing.keys().next().cloned());
        assert_eq!(open.as_deref(), Some("s1"));
    }

    #[test]
    fn send_is_dim_for_an_empty_or_blank_draft_with_chips_and_while_blocked() {
        assert!(send_is_lit("hello", false, false, false));
        assert!(!send_is_lit("", false, false, false));
        assert!(!send_is_lit("  \n", false, false, false));
        assert!(!send_is_lit("hello", false, false, true));
        // The field still holds the typed `/role add ` under the chips: the chips' draft is empty.
        assert!(!send_is_lit("/role add ", true, false, false));
    }

    /// ComposerArea.tsx:209-212: with a card in the tray, a typed `/ban bob spamming` runs the command (the command host
    /// decides), never a post of the text with the file; `//x` goes there too and is posted as `/x`.
    #[test]
    fn a_typed_command_with_a_file_in_the_tray_runs_the_command() {
        assert!(bot_area_first("/ban bob spamming", true, false));
        assert!(bot_area_first("/me waves", true, false));
        assert!(bot_area_first("//shrug", true, false));
        assert!(!bot_area_first("look at this", true, false));
        assert!(!bot_area_first("", true, false), "files alone are posted");
        assert!(bot_area_first("look at this", false, false));
        assert!(bot_area_first("look", true, true), "a picked command");
    }

    #[test]
    fn a_card_in_the_tray_lights_send_for_a_blank_draft() {
        assert!(send_is_lit("", false, true, false));
        assert!(!send_is_lit("", false, true, true), "not while blocked");
    }

    #[test]
    fn the_field_grows_to_the_css_cap() {
        assert_eq!(max_rows(), 10);
    }

    /// The web remounts the composer per conversation (`<ComposerArea key={targetId}>`): a command picked in channel X is
    /// not there to run in channel Y.
    #[gpui::test]
    fn another_channel_starts_with_an_empty_picker(cx: &mut gpui::TestAppContext) {
        use crate::screens::commands::{self, chips};
        cx.update(crate::install);
        let (x, y) = (ChannelId([1; 16]), ChannelId([2; 16]));
        let on = |channel| SlotCx {
            channel: Some(channel),
            ..SlotCx::default()
        };
        let (composer, vcx) = cx.add_window_view(Composer::new);
        composer.update(vcx, |c, _| c.set_slots(on(x)));
        let draw = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        };
        draw(vcx);
        let (w, field) = vcx.update(|window, cx| {
            (
                window.window_handle().window_id(),
                composer.read(cx).input.read(cx).focus_handle(cx),
            )
        });
        vcx.update(|_, cx| {
            commands::set_composer(w, &field, cx);
            let mut picked = chips::Chips::new("shrug".into());
            picked.values = vec!["hi".into()];
            commands::picker_state_mut(w, cx).chips = Some(picked);
            assert!(chips::draft(&on(x), &field, w, cx).is_some(), "picked in X");
        });
        composer.update(vcx, |c, _| c.set_slots(on(y)));
        draw(vcx);
        vcx.update(|_, cx| {
            assert_eq!(
                chips::draft(&on(y), &field, w, cx),
                None,
                "nothing of X in Y"
            );
        });
    }

    /// Opens `target`'s grid in a composer on channel X, moves the composer to channel Y, and says whether it is open.
    fn grid_open_after_a_switch(
        target: crate::screens::reactions::picker::Target,
        cx: &mut gpui::TestAppContext,
    ) -> bool {
        use crate::screens::reactions::picker;
        cx.update(crate::install);
        let (x, y) = (ChannelId([1; 16]), ChannelId([2; 16]));
        let on = |channel| SlotCx {
            channel: Some(channel),
            ..SlotCx::default()
        };
        let (composer, vcx) = cx.add_window_view(Composer::new);
        composer.update(vcx, |c, _| c.set_slots(on(x)));
        let draw = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        };
        draw(vcx);
        vcx.update(|window, cx| {
            picker::open(target.clone(), &on(x), None, None, window, cx);
            assert!(picker::is_open(&target, window, cx), "opened in X");
        });
        composer.update(vcx, |c, _| c.set_slots(on(y)));
        draw(vcx);
        vcx.update(|window, cx| picker::is_open(&target, window, cx))
    }

    #[gpui::test]
    fn a_channel_switch_closes_a_message_grid(cx: &mut gpui::TestAppContext) {
        use crate::screens::reactions::picker::Target;
        let target = Target::Message { key: "k".into() };
        assert!(!grid_open_after_a_switch(target, cx));
    }

    #[gpui::test]
    fn a_channel_switch_keeps_the_composer_grid(cx: &mut gpui::TestAppContext) {
        use crate::screens::reactions::picker::Target;
        assert!(grid_open_after_a_switch(Target::Composer, cx));
    }

    /// CommandPicker.tsx `PickerFrame.top`: a picked command's bar (its description and the keys' hint) is over the
    /// composer's box, in ComposerArea.tsx's `top`, not inside the box with the chips.
    #[gpui::test]
    fn a_picked_commands_bar_is_over_the_box_not_in_it(cx: &mut gpui::TestAppContext) {
        use crate::screens::commands::{self, chips};
        cx.update(crate::install);
        let x = ChannelId([1; 16]);
        let (composer, vcx) = cx.add_window_view(Composer::new);
        composer.update(vcx, |c, _| {
            c.set_slots(SlotCx {
                channel: Some(x),
                ..SlotCx::default()
            });
        });
        let draw = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        };
        draw(vcx);
        let (w, field) = vcx.update(|window, cx| {
            (
                window.window_handle().window_id(),
                composer.read(cx).input.read(cx).focus_handle(cx),
            )
        });
        vcx.update(|_, cx| {
            commands::set_composer(w, &field, cx);
            let mut picked = chips::Chips::new("shrug".into());
            picked.values = vec!["hi".into()];
            commands::picker_state_mut(w, cx).chips = Some(picked);
        });
        draw(vcx);
        draw(vcx);
        let (bar, boxed) = (
            vcx.debug_bounds("command-bar-slot"),
            vcx.debug_bounds("composer-box"),
        );
        let (bar, boxed) = (bar.expect("the bar is drawn"), boxed.expect("the box"));
        assert!(
            bar.bottom() <= boxed.top(),
            "the bar ends above the box: {bar:?} {boxed:?}"
        );
    }

    /// Task 28 item 13 (Task 9's listing): a sign-out lets go of the composer's draft. The field it shows empties (the
    /// next account never sees it), with no write of it anywhere.
    #[gpui::test]
    fn a_release_empties_the_draft_in_the_field(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let (composer, vcx) = cx.add_window_view(Composer::new);
        vcx.update(|window, cx| {
            let input = composer.read(cx).input.clone();
            input.update(cx, |s, cx| s.set_value("half a secret", window, cx));
        });
        composer.update(vcx, |c, cx| c.let_go(cx));
        vcx.run_until_parked();
        assert_eq!(
            composer.read_with(vcx, |c, cx| c.value(cx)).as_ref(),
            "",
            "the draft left the field"
        );
    }

    /// Task 30 (CommandHost.tsx:123-129, :293-296): an uncertain command's draft comes back into the composer of its
    /// conversation on the next draw, once; and when the composer next loads a conversation the person left, the draft
    /// the command memory keeps for it wins over the one that is kept.
    #[gpui::test]
    fn an_uncertain_command_reopens_its_draft(cx: &mut gpui::TestAppContext) {
        use dilla_client::features::bot::memory::CommandMemory;
        use dilla_client::state::bot::Conversation;
        cx.update(crate::install);
        let (a, b) = (ChannelId([1; 16]), ChannelId([2; 16]));
        let (composer, vcx) = cx.add_window_view(Composer::new);
        composer.update(vcx, |c, _| {
            c.set_slots(SlotCx {
                channel: Some(a),
                ..SlotCx::default()
            });
        });
        let draw = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        };
        draw(vcx);
        let w = vcx.update(|window, _| window.window_handle().window_id());
        vcx.update(|_, cx| {
            // Fix round 2 (I3): a draft left for another session (here, a client numbered 7; this composer has none, as
            // after a sign-out) is never shown, and is dropped.
            crate::screens::commands::reopen(
                w,
                Some(7),
                Conversation {
                    channel: a,
                    thread: None,
                },
                "/warn user:other reason:secret".into(),
                cx,
            );
        });
        draw(vcx);
        assert_eq!(composer.read_with(vcx, |c, cx| c.value(cx)).as_ref(), "");
        assert!(
            vcx.update(|_, cx| crate::screens::commands::picker_state(w, cx).reopen)
                .is_none(),
            "dropped unread"
        );
        vcx.update(|_, cx| {
            crate::screens::commands::reopen(
                w,
                None,
                Conversation {
                    channel: a,
                    thread: None,
                },
                "/warn user:x reason:y".into(),
                cx,
            );
        });
        draw(vcx);
        assert_eq!(
            composer.read_with(vcx, |c, cx| c.value(cx)).as_ref(),
            "/warn user:x reason:y"
        );
        assert_eq!(
            vcx.update(|_, cx| crate::screens::commands::picker_state(w, cx).draft),
            "/warn user:x reason:y",
            "the picker opens on it"
        );
        // Taken once: a later edit is not overwritten.
        vcx.update(|window, cx| {
            let input = composer.read(cx).input.clone();
            input.update(cx, |s, cx| s.set_value("/warn", window, cx));
        });
        draw(vcx);
        assert_eq!(
            composer.read_with(vcx, |c, cx| c.value(cx)).as_ref(),
            "/warn"
        );
        // Another conversation the person comes back to: the memory's draft wins over the stored one, once.
        let at_b = Conversation {
            channel: b,
            thread: None,
        };
        let mut memory = CommandMemory::default();
        memory.uncertain(at_b, "/topic text:z", [1; 16], "topic\0text=z");
        let stored = || "old".to_owned();
        assert_eq!(
            loaded_draft(memory.take_reopen(at_b), stored),
            "/topic text:z"
        );
        assert_eq!(loaded_draft(memory.take_reopen(at_b), stored), "old");
        assert_eq!(loaded_draft(None, String::new), "");
    }

    /// Board L10: the field itself says why it is closed, and invites nobody to write.
    #[test]
    fn a_dm_with_a_deleted_account_says_so_in_the_field() {
        assert_eq!(placeholder(None, "@Mira"), "Message @Mira");
        let changed = Some(Blocked::Trust("privacy.changed"));
        assert_eq!(placeholder(changed, "@Mira"), "Message @Mira");
        assert_eq!(
            placeholder(Some(Blocked::Deleted), "@a deleted account"),
            "This account was deleted."
        );
    }

    /// Task 2c: a DM with a member whose identity changed (the core's gate holds `E_UMK_CHANGED`): the composer is paused
    /// on `composer_block`'s key, draws the paused line with its text, and neither Send nor Enter sends the draft. The
    /// same composer with the gate lifted sends it (the control).
    #[gpui::test]
    fn a_changed_member_pauses_the_composer(cx: &mut gpui::TestAppContext) {
        use dilla_client::state::dms::{DM_KIND_PAIR, DmSummary};
        use dilla_client::state::trust::{SendBlock, TrustBlock, TrustSummary};
        use dilla_client::state::{AppState, ChannelGroupState, UserId};
        cx.update(crate::install);
        let (me, mira, dm) = (UserId([8; 16]), UserId([3; 16]), ChannelId([5; 16]));
        let mut state = AppState::default();
        state.account.user_id = Some(me);
        state.dms.list = Some(vec![DmSummary {
            id: dm,
            kind: DM_KIND_PAIR,
            members: vec![me, mira],
            deleted: Vec::new(),
            group: ChannelGroupState::Active,
        }]);
        state.trust.loaded = true;
        state.trust.contacts.push(TrustSummary {
            user_id: mira,
            name: "Mira".into(),
            shared: true,
            umk: "aa".repeat(32),
            first_seen: 1,
            verified: false,
            changed_umk: Some("bb".repeat(32)),
            unlisted: false,
            removed_in: Vec::new(),
            blocked: None,
        });
        state.trust.send_blocks.insert(
            dm,
            SendBlock {
                code: TrustBlock::UmkChanged,
                own: false,
            },
        );
        let open = {
            let mut s = state.clone();
            s.trust.send_blocks.clear();
            s.trust.contacts[0].removed_in.push(dm);
            s
        };
        let (composer, vcx) = cx.add_window_view(Composer::new);
        let sent = std::rc::Rc::new(std::cell::Cell::new(0));
        vcx.update(|_, cx| {
            let sent = sent.clone();
            cx.subscribe(&composer, move |_, _: &Sent, _| sent.set(sent.get() + 1))
                .detach();
        });
        let on = |s: AppState| SlotCx {
            channel: Some(dm),
            state: std::sync::Arc::new(s),
            ..SlotCx::default()
        };
        composer.update(vcx, |c, _| c.set_slots(on(state.clone())));
        let draw = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        };
        draw(vcx);
        assert_eq!(
            composer.read_with(vcx, |c, _| c.blocked()),
            Some(Blocked::Trust("privacy.changed")),
            "paused on composer_block's key"
        );
        assert_eq!(
            crate::screens::dms::conversation::composer_block(&state, dm),
            Some("privacy.changed")
        );
        assert_eq!(
            paused_line(
                Blocked::Trust("privacy.changed"),
                "",
                crate::screens::shell::Clock::Local
            ),
            t("privacy.changed"),
            "the paused line is the translated reason"
        );
        assert!(
            vcx.debug_bounds("composer-paused").is_some(),
            "the paused line is drawn"
        );
        let type_draft = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| {
                let input = composer.read(cx).input.clone();
                input.update(cx, |s, cx| s.set_value("hello Mira", window, cx));
            });
        };
        type_draft(vcx);
        // Send (the button's click runs `send`), then Enter in the field.
        composer.update_in(vcx, |c, window, cx| c.send(window, cx));
        vcx.update(|_, cx| {
            let input = composer.read(cx).input.clone();
            input.update(cx, |_, cx| {
                cx.emit(InputEvent::PressEnter {
                    secondary: false,
                    shift: false,
                });
            });
        });
        draw(vcx);
        assert_eq!(sent.get(), 0, "nothing was sent");
        assert_eq!(
            composer.read_with(vcx, |c, cx| c.value(cx)).as_ref(),
            "hello Mira",
            "the draft stays in the field"
        );
        // The control: the gate lifted (a validated Remove), the same Send sends it.
        composer.update(vcx, |c, _| c.set_slots(on(open)));
        draw(vcx);
        assert_eq!(composer.read_with(vcx, |c, _| c.blocked()), None);
        assert!(vcx.debug_bounds("composer-paused").is_none());
        composer.update_in(vcx, |c, window, cx| c.send(window, cx));
        draw(vcx);
        assert_eq!(sent.get(), 1, "the open composer sends");
    }

    /// A server with one text channel, the viewer holding only @everyone (allow `everyone_allow`), and one mentionable
    /// role "mods" at position 1. `read` says whether the roles slice (access, overwrites) has been read.
    fn world(
        everyone_allow: u32,
        read: bool,
    ) -> (dilla_client::state::AppState, ChannelId, [u8; 16]) {
        use dilla_client::features::roles::perm;
        use dilla_client::state::channels::{ChannelGroupState, Community};
        use dilla_client::state::roles::{CommunityAccess, RoleSummary};
        use dilla_client::state::{AppState, CommunityId, UserId};
        let (community, channel, everyone) = (CommunityId([1; 16]), ChannelId([2; 16]), [3; 16]);
        let me = UserId([4; 16]);
        let mut s = AppState::default();
        s.account.user_id = Some(me);
        s.communities.push(Community {
            id: community,
            name: "c".into(),
            owner: UserId([9; 16]),
            policy_version: 0,
        });
        s.channels.push(Channel {
            id: channel,
            community_id: community,
            kind: 0,
            mode: 0,
            name: "general".into(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: ChannelGroupState::Active,
            private: false,
        });
        s.members.insert(
            community,
            vec![Member {
                user_id: me,
                username: "me".into(),
                display: String::new(),
                kind: 0,
                role_ids: Vec::new(),
                status_msg: String::new(),
                bio: String::new(),
            }],
        );
        let role = |id: [u8; 16], name: &str, position: u32, allow: u32| RoleSummary {
            id,
            name: name.into(),
            color: 0,
            position,
            hoist: false,
            mentionable: position > 0,
            allow,
            deny: 0,
            members: 1,
        };
        s.roles.roles.insert(
            community,
            vec![
                role(
                    everyone,
                    "@everyone",
                    0,
                    everyone_allow | perm::VIEW_CHANNEL,
                ),
                role([5; 16], "mods", 1, 0),
            ],
        );
        if read {
            s.roles.access.insert(
                community,
                CommunityAccess {
                    loaded: true,
                    everyone_id: Some(everyone),
                    ..CommunityAccess::default()
                },
            );
            s.roles.overwrites.entry(community).or_default();
        }
        (s, channel, everyone)
    }

    /// Review IJ m2: an edit's rights are read from the state at its save: bits that load after the editor opened (and
    /// deny @everyone) take the broadcast away; a role the message already names stays encodable.
    #[test]
    fn an_edit_s_rights_follow_the_state_it_is_saved_in() {
        use crate::screens::messages::ui::edit_rights;
        use dilla_client::features::roles::perm;
        let (unread, channel, _) = world(0, false);
        let body = format!("hi <@{}>", "05".repeat(16));
        let (broadcast, roles) = edit_rights(&unread, channel, &body, &[]);
        assert!(broadcast, "bits unknown: the shell's rule offers it");
        assert_eq!(roles.len(), 1);
        let (read, channel, _) = world(0, true);
        let (broadcast, roles) = edit_rights(&read, channel, &body, &[]);
        assert!(!broadcast, "the bits loaded and deny it");
        assert_eq!(roles.len(), 1, "the role the message names stays");
        let (allowed, channel, _) = world(perm::MENTION_EVERYONE, true);
        assert!(edit_rights(&allowed, channel, &body, &[]).0);
    }

    #[test]
    fn a_picked_everyone_and_role_are_posted_as_mentions() {
        use dilla_client::features::roles::perm;
        let (s, channel, _) = world(perm::MENTION_EVERYONE, true);
        let (broadcast, roles) = mention_rights(&s, Some(channel));
        assert!(broadcast);
        assert_eq!(
            encode_draft("@everyone and @mods", &[], broadcast, &roles),
            format!("<@everyone> and <@{}>", "05".repeat(16)),
        );
    }

    #[test]
    fn the_channel_s_overwrite_decides_the_broadcast_right() {
        use dilla_client::features::roles::perm;
        use dilla_client::state::roles::OverwriteSummary;
        let (mut s, channel, everyone) = world(perm::MENTION_EVERYONE, true);
        let community = s.channel(channel).unwrap().community_id;
        s.roles.overwrites.entry(community).or_default().insert(
            channel,
            vec![OverwriteSummary {
                kind: 0,
                target_id: everyone,
                allow: 0,
                deny: perm::MENTION_EVERYONE,
            }],
        );
        let (broadcast, roles) = mention_rights(&s, Some(channel));
        assert!(!broadcast, "the channel denies it");
        assert_eq!(
            encode_draft("@everyone", &[], broadcast, &roles),
            "@everyone"
        );
        // And a channel can grant it to someone the server does not.
        let (mut s, channel, everyone) = world(0, true);
        let (broadcast, _) = mention_rights(&s, Some(channel));
        assert!(!broadcast);
        s.roles.overwrites.entry(community).or_default().insert(
            channel,
            vec![OverwriteSummary {
                kind: 0,
                target_id: everyone,
                allow: perm::MENTION_EVERYONE,
                deny: 0,
            }],
        );
        assert!(mention_rights(&s, Some(channel)).0, "the channel allows it");
    }

    #[test]
    fn while_the_rights_are_unknown_a_server_channel_offers_the_broadcast() {
        let (s, channel, _) = world(0, false);
        assert!(mention_rights(&s, Some(channel)).0);
        assert!(!mention_rights(&s, None).0, "no channel (a DM)");
    }

    /// A composer over `s`, aimed at `channel`, its field holding `draft` with the caret at the end.
    fn hash_composer<'a>(
        cx: &'a mut gpui::TestAppContext,
        s: dilla_client::state::AppState,
        channel: Option<ChannelId>,
        draft: &str,
    ) -> (Entity<Composer>, &'a mut gpui::VisualTestContext) {
        cx.update(crate::install);
        let (composer, vcx) = cx.add_window_view(Composer::new);
        composer.update(vcx, |c, _| {
            c.set_slots(SlotCx {
                channel,
                state: std::sync::Arc::new(s),
                ..SlotCx::default()
            })
        });
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        vcx.run_until_parked();
        let n = draft.chars().count();
        vcx.update(|window, cx| {
            let input = composer.read(cx).input.clone();
            set_input_text(&input, draft, Some(n), window, cx);
        });
        (composer, vcx)
    }

    #[gpui::test]
    fn a_hash_lists_channels_and_a_pick_inserts_the_name(cx: &mut gpui::TestAppContext) {
        let (mut s, channel, _) = world(0, true);
        s.communities[0].owner = s.account.user_id.unwrap();
        let (composer, vcx) = hash_composer(cx, s, Some(channel), "see #ge");
        let options = composer.read_with(vcx, |c, cx| c.open_options(cx));
        assert_eq!(options.len(), 1);
        assert_eq!(options[0].primary, "#general");
        assert_eq!(options[0].insert, "#general ");
        vcx.update(|window, cx| {
            let input = composer.read(cx).input.clone();
            composer.update(cx, |c, cx| {
                c.mentions.insert(&options[0], &input, window, cx)
            });
        });
        assert_eq!(
            composer.read_with(vcx, |c, cx| c.value(cx)).as_ref(),
            "see #general "
        );
        let none = composer.read_with(vcx, |c, cx| c.open_options(cx));
        assert!(none.is_empty(), "a picked name closes the list");
        // A new `#` elsewhere opens again; Escape closes it.
        vcx.update(|window, cx| {
            let input = composer.read(cx).input.clone();
            set_input_text(&input, "so see #ge", Some(10), window, cx);
        });
        let again = composer.read_with(vcx, |c, cx| c.open_options(cx));
        assert_eq!(again.len(), 1);
        vcx.update(|window, cx| {
            let input = composer.read(cx).input.clone();
            composer.update(cx, |c, cx| {
                assert!(c.mentions.nav("escape", &again, &input, window, cx))
            });
        });
        assert!(
            composer
                .read_with(vcx, |c, cx| c.open_options(cx))
                .is_empty()
        );
    }

    #[gpui::test]
    fn a_hash_in_a_dm_opens_nothing(cx: &mut gpui::TestAppContext) {
        let (mut s, _, _) = world(0, true);
        s.communities[0].owner = s.account.user_id.unwrap();
        let dm = ChannelId([7; 16]);
        let (composer, vcx) = hash_composer(cx, s.clone(), Some(dm), "see #ge");
        assert!(
            composer
                .read_with(vcx, |c, cx| c.open_options(cx))
                .is_empty()
        );
        let (composer, vcx) = hash_composer(cx, s, None, "see #");
        assert!(
            composer
                .read_with(vcx, |c, cx| c.open_options(cx))
                .is_empty()
        );
    }
}
