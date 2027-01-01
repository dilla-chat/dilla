//! The engine's state, shaped for the phones' screens (SURFACE.md, "Records"). Pure: a copy of `AppState` in, records out,
//! no network and no store. Both phones read the same records, so the rules here are written and tested once.

use dilla_client::state::{
    AppState, Channel, ChannelGroupState, ChannelId, DividerKey, Member, Provenance, Timeline,
    TimelineItem, TimelineItemState, UserId,
};

/// A day in milliseconds.
const DAY_MS: i64 = 86_400_000;
/// Two messages of one author further apart than this begin two groups.
const GROUP_GAP_S: u64 = 7 * 60;

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 32 hex digits, either case, into 16 bytes.
pub fn id16(text: &str) -> Option<[u8; 16]> {
    if text.len() != 32 || !text.is_ascii() {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, uniffi::Record)]
pub struct Badge {
    pub unread: u32,
    pub mentions: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Phase {
    Loading,
    Ready,
    /// The store holds no account: a sign-in on this phone did not finish.
    NoAccount,
    Revoked,
    Failed,
    /// This app is too old for the instance.
    TooOld,
    /// The instance is too old for this app.
    InstanceTooOld,
    FactorSetup,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Connection {
    Offline,
    Connecting,
    Online,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct StatusView {
    pub phase: Phase,
    pub failure: Option<String>,
    pub connection: Connection,
    pub user_id: Option<String>,
    pub username: String,
    /// The history restore after a sign-in with the recovery key: counts only.
    pub restore: RestoreView,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum RestorePhase {
    /// No restore under way (none owed, or the next attempt waits).
    None,
    /// `done` of `total` chunks of the archive were read, newest first.
    Restoring,
    /// The chunks are read and `joining` conversations they name are still to join (the restore's join pass).
    Joining,
    /// Every chunk was tried; `gaps` could not be restored.
    Done,
    /// The account has no history archive at all: nothing can be restored ("No history backup was found.").
    NoArchive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct RestoreView {
    pub phase: RestorePhase,
    pub done: u32,
    pub total: u32,
    /// Conversations still to join; 0 unless `phase` is `Joining`.
    pub joining: u32,
    pub gaps: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ChannelKind {
    Text,
    Voice,
    Category,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ChannelView {
    pub id: String,
    pub name: String,
    pub kind: ChannelKind,
    pub parent_id: Option<String>,
    pub position: u32,
    pub is_private: bool,
    pub badge: Badge,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ServerView {
    pub id: String,
    pub name: String,
    pub badge: Badge,
    pub channels: Vec<ChannelView>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct HomeView {
    pub loaded: bool,
    pub servers: Vec<ServerView>,
    pub dm_badge: Badge,
    /// The voice channels with people in them (SURFACE.md, "Voice, v1"); empty until the voice list has come.
    #[cfg(feature = "voice")]
    pub voice_rows: Vec<crate::VoiceRowView>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PersonView {
    pub id: String,
    pub name: String,
    pub handle: String,
    pub is_bot: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum LineKind {
    Text,
    Picture,
    File,
    Other,
    Deleted,
    CannotRead,
    /// From somebody this person blocked: `text` is empty, the line says "Blocked message".
    Blocked,
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct LastLine {
    pub author_is_me: bool,
    pub author: String,
    pub text: String,
    pub at_ms: i64,
    pub kind: LineKind,
    /// Which day `at_ms` is from today, in the phone's offset: the row reads "10:42", "Yesterday", "Mon" or a date.
    pub day: DayHint,
}

/// How far back a time's day lies, by calendar day in the phone's offset (the desktop's `days_between`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum DayHint {
    /// Today, or later (a clock ahead): the time, "10:42".
    Today,
    /// "Yesterday".
    Yesterday,
    /// Two to six days ago: the weekday, "Mon".
    ThisWeek,
    /// A week ago or more: the date.
    Older,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct DmRowView {
    pub id: String,
    pub is_group: bool,
    pub title: String,
    pub people: Vec<PersonView>,
    pub last: Option<LastLine>,
    pub badge: Badge,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct DmsView {
    pub loaded: bool,
    pub rows: Vec<DmRowView>,
}

/// What a conversation's page shows besides its rows: one mapping for both phones (the review's I3). Never loading for good,
/// never "nothing here yet" for one that could not be read.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ConversationState {
    /// Its group is held and its timeline read: the rows, and the field open.
    Ready,
    /// Its group or its timeline is not there yet: loading (slow after the phones' own time). Rows the store holds may stand.
    Joining,
    /// This device is not in its group: the field is closed, "waits to be let in". With `rejoin`, it was in and waits to be
    /// let back (the desktop's `conversation.waitingRejoin.*`); its rows stand.
    NotAMember { rejoin: bool },
    /// Not a conversation this app can read (a voice channel, a mode it does not know): the update.
    Unsupported,
    /// It cannot be shown: never empty, never loading. `can_retry`: a Try again (`open` once more) may help.
    Failed {
        reason: FailReason,
        code: String,
        can_retry: bool,
    },
}

/// Why a page failed, for its words.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum FailReason {
    /// The instance refused the list of removed messages: the desktop's `shell.log.feedRefused`. No rows are shown.
    FeedRefused,
    /// That list does not hold together: the desktop's `shell.log.feedInvalid`. No rows are shown.
    FeedInvalid,
    /// The last `open` failed with `code`.
    Open,
}

/// The older messages' line at the top of the rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Earlier {
    /// There are older ones: "Load earlier" (the desktop's `shell.log.earlier`).
    Idle,
    /// `loadEarlier` runs: "Getting earlier messages…" (`history.loading`).
    Loading,
    /// The last `loadEarlier` failed: Try again.
    Failed,
    /// None older on this phone or the server: the beginning.
    NoMore,
}

/// A block of a message's body, as the desktop draws it.
#[derive(Clone, PartialEq, Eq, uniffi::Enum)]
pub enum BlockView {
    /// Runs of text, line breaks included.
    Text { spans: Vec<SpanView> },
    /// A fenced code block, its language as the sender typed it.
    Code { text: String, lang: Option<String> },
    /// `> ` lines.
    Quote { spans: Vec<SpanView> },
    /// `#`, `##` or `###` (deeper is 3).
    Heading { level: u8, spans: Vec<SpanView> },
    /// A list. Not `List`: a variant of that name shadows Kotlin's `List` inside the generated sealed class.
    ListBlock {
        ordered: bool,
        start: u32,
        items: Vec<ListItemView>,
    },
    /// A pipe table: the header's cells, then rows of the header's width.
    Table {
        head: Vec<CellView>,
        rows: Vec<TableRowView>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ListItemView {
    pub spans: Vec<SpanView>,
    /// The list under a top-level item (one level deep, as the desktop's).
    pub nested: Option<NestedListView>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct NestedListView {
    pub ordered: bool,
    pub start: u32,
    pub items: Vec<CellView>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CellView {
    pub spans: Vec<SpanView>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct TableRowView {
    pub cells: Vec<CellView>,
}

/// A run of text with one style.
#[derive(Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct SpanView {
    /// What is shown: for a link, the text it shows (a bare link: the address it opens, whole, as the desktop shows it);
    /// for a mention, its pill's label; for a custom emoji, `:name:`.
    pub text: String,
    pub strong: bool,
    pub em: bool,
    pub strike: bool,
    /// Inline code.
    pub code: bool,
    /// Muted, as the desktop's third ink: the ` (host)` after a named link's text, the destination always in view.
    pub muted: bool,
    /// The spoiler this run is in, numbered in the message's order: drawn hidden until pressed.
    pub spoiler: Option<u32>,
    /// The full address the run opens (the normalised one the desktop opens).
    pub link: Option<String>,
    /// A bare link's address as the phones show it (round 5's rule, [`shown_link`]); `None` for any other run. `text`
    /// stays the whole address, for copying.
    pub shown: Option<String>,
    pub mention: Option<MentionView>,
    /// A custom emoji: its name and id (32 hex digits); `text` is `:name:` until the phones draw the picture.
    pub emoji: Option<EmojiView>,
}

/// A mention pill, by the desktop's rule (`mention_pill`, `channel_pill`).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum MentionView {
    /// A person; `me` when it is this person.
    Person {
        id: String,
        me: bool,
    },
    /// `@everyone` or `@here`; `me` when the message mentions this person that way.
    Everyone {
        me: bool,
    },
    Here {
        me: bool,
    },
    /// Somebody no member list knows: `@` and the id's first eight digits.
    Unknown,
    /// A channel: `#name` and its id when this person may see it, else `#unknown` (`id` `None`), opening nothing.
    Channel {
        id: Option<String>,
    },
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct EmojiView {
    pub name: String,
    pub id: String,
}

/// What the engine knows of a page beyond the client's state: its last `open` and `loadEarlier`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    /// The code of the last `open`, when it failed.
    pub open_failure: Option<String>,
    pub loading_earlier: bool,
    pub earlier_failed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum MessageState {
    Sent,
    Sending,
    Failed,
    CannotRead,
    Deleted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ReplyState {
    There,
    Deleted,
    Missing,
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct ReplyView {
    pub id: String,
    pub state: ReplyState,
    pub author: Option<PersonView>,
    pub excerpt: String,
    /// The quoted message is by somebody this person blocked: `excerpt` is empty, and the quote reads "Blocked message".
    pub blocked: bool,
    /// The quoted message is this person's own (any of their devices), as `MessageView.own`: the quote says "You".
    pub mine: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ReactionView {
    pub emoji: String,
    pub count: u32,
    pub mine: bool,
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct MessageView {
    pub key: String,
    pub id: Option<String>,
    pub seq: Option<u64>,
    pub author: Option<PersonView>,
    pub own: bool,
    pub from_this_phone: bool,
    pub at_ms: i64,
    pub text: String,
    /// `text` as the desktop's markdown reads it (dilla-client's `features::markdown`, the desktop's own parser): blocks of
    /// styled runs. Draw this.
    pub body: Vec<BlockView>,
    pub state: MessageState,
    pub failure: Option<String>,
    pub edited: bool,
    pub starts_group: bool,
    pub reply: Option<ReplyView>,
    pub reactions: Vec<ReactionView>,
    pub mentions_me: bool,
    pub has_files: bool,
    /// Where the message came from: live, this account's archive, or history another member shared.
    pub origin: Origin,
    /// Under this message, "Shared by {name}": set on the last message of a group's run shared by one member.
    pub shared_below: Option<PersonView>,
    /// Removed, and this device could not check who removed it.
    pub removal_unchecked: bool,
    /// From somebody this person blocked: drawn as one line, "Blocked message — show", until it is shown.
    pub blocked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Origin {
    Live,
    /// From this account's archive.
    Archive,
    /// History another member shared; `by` is who, where it is known.
    Shared {
        by: Option<PersonView>,
    },
}

// A day line is small beside a message; the lists are short, and a box would be one more allocation per row.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum RowView {
    Day {
        key: String,
        day_start_ms: i64,
    },
    Message {
        message: MessageView,
    },
    /// Earlier messages that were not shared with this device, or (`unchecked`) that could not be checked yet: one line, no message.
    HistoryGap {
        key: String,
        unchecked: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ConversationView {
    pub id: String,
    pub is_dm: bool,
    pub title: String,
    pub server_id: Option<String>,
    pub server_name: Option<String>,
    pub people: Vec<PersonView>,
    pub state: ConversationState,
    pub earlier: Earlier,
    /// Messages may have been written here before this device came: an empty page says "Messages sent before this device
    /// joined are not shown." (the desktop's `shell.log.empty`), else only "nothing here yet." (`shell.log.emptyMade`).
    pub joined_later: bool,
    pub rows: Vec<RowView>,
    pub new_from_key: Option<String>,
}

// ---- Debug without the words (R21, as the desktop's): a failed test or a panic prints lengths, never decrypted text.

use dilla_client::state::Redacted;

/// An optional text, redacted.
struct MaybeRedacted<'a>(Option<&'a str>);

impl std::fmt::Debug for MaybeRedacted<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            Some(t) => write!(f, "Some({:?})", Redacted(t)),
            None => f.write_str("None"),
        }
    }
}

impl std::fmt::Debug for LastLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LastLine")
            .field("author_is_me", &self.author_is_me)
            .field("text", &Redacted(&self.text))
            .field("at_ms", &self.at_ms)
            .field("kind", &self.kind)
            .field("day", &self.day)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for BlockView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text { spans } => f.debug_tuple("Text").field(spans).finish(),
            Self::Code { text, lang } => f
                .debug_struct("Code")
                .field("text", &Redacted(text))
                .field("lang", &MaybeRedacted(lang.as_deref()))
                .finish(),
            Self::Quote { spans } => f.debug_tuple("Quote").field(spans).finish(),
            Self::Heading { level, spans } => {
                f.debug_tuple("Heading").field(level).field(spans).finish()
            }
            Self::ListBlock {
                ordered,
                start,
                items,
            } => f
                .debug_struct("ListBlock")
                .field("ordered", ordered)
                .field("start", start)
                .field("items", items)
                .finish(),
            Self::Table { head, rows } => f
                .debug_struct("Table")
                .field("head", head)
                .field("rows", rows)
                .finish(),
        }
    }
}

impl std::fmt::Debug for SpanView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpanView")
            .field("text", &Redacted(&self.text))
            .field("strong", &self.strong)
            .field("em", &self.em)
            .field("strike", &self.strike)
            .field("code", &self.code)
            .field("muted", &self.muted)
            .field("spoiler", &self.spoiler)
            .field("link", &MaybeRedacted(self.link.as_deref()))
            .field("shown", &MaybeRedacted(self.shown.as_deref()))
            .field("mention", &self.mention)
            .field("emoji", &self.emoji)
            .finish()
    }
}

impl std::fmt::Debug for EmojiView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EmojiView")
            .field("name", &Redacted(&self.name))
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for ReplyView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReplyView")
            .field("id", &self.id)
            .field("state", &self.state)
            .field("author", &self.author)
            .field("excerpt", &Redacted(&self.excerpt))
            .field("blocked", &self.blocked)
            .field("mine", &self.mine)
            .finish()
    }
}

impl std::fmt::Debug for MessageView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MessageView")
            .field("key", &self.key)
            .field("id", &self.id)
            .field("seq", &self.seq)
            .field("author", &self.author)
            .field("own", &self.own)
            .field("from_this_phone", &self.from_this_phone)
            .field("at_ms", &self.at_ms)
            .field("text", &Redacted(&self.text))
            .field("body", &self.body)
            .field("state", &self.state)
            .field("failure", &self.failure)
            .field("edited", &self.edited)
            .field("starts_group", &self.starts_group)
            .field("reply", &self.reply)
            .field("reactions", &self.reactions)
            .field("mentions_me", &self.mentions_me)
            .field("has_files", &self.has_files)
            .field("origin", &self.origin)
            .field("shared_below", &self.shared_below)
            .field("removal_unchecked", &self.removal_unchecked)
            .field("blocked", &self.blocked)
            .finish()
    }
}

// ---- Status

pub fn status(s: &AppState) -> StatusView {
    use dilla_client::state::{AccountFailure, AccountPhase, ConnectionStatus};
    let account = &s.account;
    let failure = account.failure;
    let phase = match (&account.phase, failure) {
        // `Client::start` on a store without an identity: an earlier sign-in on this phone did not finish.
        (_, Some(AccountFailure::Broken)) => Phase::NoAccount,
        (AccountPhase::Loading, _) => Phase::Loading,
        (AccountPhase::Ready, _) => Phase::Ready,
        (AccountPhase::FactorSetup, _) => Phase::FactorSetup,
        (AccountPhase::Revoked, _) => Phase::Revoked,
        (AccountPhase::VersionRefused { instance: true, .. }, _) => Phase::InstanceTooOld,
        (AccountPhase::VersionRefused { .. }, _) => Phase::TooOld,
        (AccountPhase::Failed, _) => Phase::Failed,
    };
    StatusView {
        phase,
        failure: failure.map(|f| f.code().to_owned()),
        connection: match s.connection.status {
            ConnectionStatus::Offline => Connection::Offline,
            ConnectionStatus::Connecting => Connection::Connecting,
            ConnectionStatus::Online => Connection::Online,
        },
        user_id: account.user_id.map(|u| u.hex()),
        username: account.username.clone(),
        restore: restore(&s.restore, s.restore_joining),
    }
}

fn restore(r: &dilla_client::state::restore::RestoreState, joining: u32) -> RestoreView {
    use dilla_client::state::restore::RestoreState;
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let (phase, done, total, gaps) = match r {
        RestoreState::Idle => (RestorePhase::None, 0, 0, 0),
        RestoreState::Running { done, total } => (RestorePhase::Restoring, *done, *total, 0),
        RestoreState::Done { gaps } => (RestorePhase::Done, 0, 0, count(gaps.len())),
        RestoreState::NoArchive => (RestorePhase::NoArchive, 0, 0, 0),
    };
    // The join pass runs once the chunks are read: after `Done`, and after a restart, where the state stays `Idle`.
    let (phase, joining) = match phase {
        RestorePhase::None | RestorePhase::Done if joining > 0 => (RestorePhase::Joining, joining),
        _ => (phase, 0),
    };
    RestoreView {
        phase,
        done,
        total,
        joining,
        gaps,
    }
}

// ---- Home

fn badge(s: &AppState, id: ChannelId) -> Badge {
    s.unread.get(&id).map_or_else(Badge::default, |b| Badge {
        unread: b.unread,
        mentions: b.mentions,
    })
}

fn channel_kind(c: &Channel) -> ChannelKind {
    match c.kind {
        _ if c.is_text() => ChannelKind::Text,
        1 => ChannelKind::Voice,
        2 => ChannelKind::Category,
        _ => ChannelKind::Other,
    }
}

pub fn home(s: &AppState) -> HomeView {
    let servers = s.communities.iter().map(|community| {
        let channels: Vec<ChannelView> = s
            .channels
            .iter()
            .filter(|c| c.community_id == community.id)
            .map(|c| ChannelView {
                id: c.id.hex(),
                name: c.name.clone(),
                kind: channel_kind(c),
                parent_id: c.parent_id.map(|p| p.hex()),
                position: c.position,
                is_private: c.private,
                badge: badge(s, c.id),
            })
            .collect();
        let total = channels.iter().fold(Badge::default(), |t, c| Badge {
            unread: t.unread + c.badge.unread,
            mentions: t.mentions + c.badge.mentions,
        });
        ServerView {
            id: community.id.hex(),
            name: community.name.clone(),
            badge: total,
            channels,
        }
    });
    let dm = dilla_client::features::dms::home_counts(s);
    HomeView {
        loaded: s.communities_loaded,
        servers: servers.collect(),
        dm_badge: Badge {
            unread: dm.unread,
            mentions: dm.mentions,
        },
        #[cfg(feature = "voice")]
        voice_rows: crate::voice::voice_rows(s),
    }
}

// ---- People

fn member(s: &AppState, user: UserId) -> Option<&Member> {
    s.members.values().flatten().find(|m| m.user_id == user)
}

/// A person as the screens name them: the display name, else the username; a person no member list has yet is named by
/// the first eight digits of their id, as the desktop does.
pub fn person(s: &AppState, user: UserId) -> PersonView {
    let found = member(s, user);
    PersonView {
        id: user.hex(),
        name: found.map_or_else(
            || user.hex()[..8].to_owned(),
            |m| dilla_client::features::members::member_name(m).to_owned(),
        ),
        handle: found.map(|m| m.username.clone()).unwrap_or_default(),
        is_bot: found.is_some_and(|m| m.kind == 1),
    }
}

/// A DM's title: the other members' names joined by ", ", or this account's own name in a DM with itself (the desktop's
/// `dm_title`; dilla-client named it until alpha.53).
fn dm_title(s: &AppState, d: &dilla_client::state::dms::DmSummary) -> String {
    let own = s.account.user_id;
    let names: Vec<String> = d
        .members
        .iter()
        .filter(|m| Some(**m) != own)
        .map(|m| person(s, *m).name)
        .collect();
    if names.is_empty() {
        s.account.username.clone()
    } else {
        names.join(", ")
    }
}

// ---- What a short form hides

/// The desktop's rule (`timeline::from_blocked`, T15): a stored message of somebody else, whose author this person blocked.
fn from_blocked(s: &AppState, i: &TimelineItem) -> bool {
    i.state == TimelineItemState::Ok
        && !i.own
        && i.sender_user.is_some_and(|u| s.blocked.contains(&u))
}

/// The words for what a preview hides: the desktop's `emoji.spoiler` (the phones are in English in v0).
fn words() -> dilla_client::features::notify::Text {
    std::sync::Arc::new(|key: &str, _: &[(&str, &str)]| {
        if key == "emoji.spoiler" {
            "spoiler".to_owned()
        } else {
            key.to_owned()
        }
    })
}

/// A whole message told in one line: its spoilers hidden, as every preview of the desktop's (alpha.52).
fn told(body: &str) -> String {
    dilla_client::features::notify::hide_spoilers(body, &words()).into_owned()
}

/// An excerpt that may end inside a spoiler: everything from its first mark is hidden, as the word `emoji.spoiler` says.
/// dilla-client's `notify::hide_after_mark` was this until alpha.53 removed it (the desktop's last use of it went with the
/// moderation log's excerpts); the phones keep the rule for a reply's excerpt.
fn excerpt(text: &str) -> String {
    match text.split_once("||") {
        Some((before, _)) => format!("{before}{}", words()("emoji.spoiler", &[])),
        None => text.to_owned(),
    }
}

// ---- DMs

fn line_kind(s: &AppState, i: &TimelineItem) -> LineKind {
    if from_blocked(s, i) {
        return LineKind::Blocked;
    }
    match i.state {
        TimelineItemState::Deleted => LineKind::Deleted,
        TimelineItemState::CannotRead => LineKind::CannotRead,
        _ if !i.body.trim().is_empty() => LineKind::Text,
        _ if i.attachments.iter().any(|a| a.mime.starts_with("image/")) => LineKind::Picture,
        _ if !i.attachments.is_empty() => LineKind::File,
        _ => LineKind::Other,
    }
}

pub fn dms(s: &AppState, offset_min: i32, now_ms: i64) -> DmsView {
    let own = s.account.user_id;
    let Some(list) = &s.dms.list else {
        return DmsView {
            loaded: false,
            rows: Vec::new(),
        };
    };
    let mut rows: Vec<(i64, DmRowView)> = list
        .iter()
        .filter_map(|d| {
            let others: Vec<UserId> = d
                .members
                .iter()
                .copied()
                .filter(|m| Some(*m) != own)
                .collect();
            let is_group = d.peer(own).is_none() && others.len() != 1;
            // The conversation with one person who is blocked is not listed; a group with them stays.
            if !is_group && others.iter().any(|o| s.blocked.contains(o)) {
                return None;
            }
            let last = s.timelines.get(&d.id).and_then(|t| t.items.last());
            let at = last.map_or(0, |i| ms(i.ts));
            let row = DmRowView {
                id: d.id.hex(),
                is_group,
                title: dm_title(s, d),
                people: others.iter().map(|o| person(s, *o)).collect(),
                last: last.map(|i| LastLine {
                    author_is_me: i.mine(own),
                    author: i.sender_user.map(|u| person(s, u).name).unwrap_or_default(),
                    text: if from_blocked(s, i) {
                        String::new()
                    } else {
                        told(&i.body)
                    },
                    at_ms: at,
                    kind: line_kind(s, i),
                    day: day_hint(at, now_ms, offset_min),
                }),
                badge: badge(s, d.id),
            };
            Some((at, row))
        })
        .collect();
    // Newest first; those without a message keep the engine's order, after the others.
    rows.sort_by_key(|r| std::cmp::Reverse(r.0));
    DmsView {
        loaded: true,
        rows: rows.into_iter().map(|(_, r)| r).collect(),
    }
}

// ---- A conversation

fn ms(ts_s: u64) -> i64 {
    i64::try_from(ts_s)
        .unwrap_or(i64::MAX / 1000)
        .saturating_mul(1000)
}

/// The day of `at_ms` in the phone's offset, as a number of days since 1970.
fn day_of(at_ms: i64, offset_min: i32) -> i64 {
    (at_ms + i64::from(offset_min) * 60_000).div_euclid(DAY_MS)
}

fn message_state(i: &TimelineItem) -> MessageState {
    match i.state {
        TimelineItemState::Ok => MessageState::Sent,
        TimelineItemState::Pending => MessageState::Sending,
        TimelineItemState::Failed => MessageState::Failed,
        TimelineItemState::CannotRead => MessageState::CannotRead,
        TimelineItemState::Deleted => MessageState::Deleted,
    }
}

/// How far back `at_ms`'s day lies from `now_ms`'s, by calendar day in the phone's offset.
fn day_hint(at_ms: i64, now_ms: i64, offset_min: i32) -> DayHint {
    match day_of(now_ms, offset_min) - day_of(at_ms, offset_min) {
        ..=0 => DayHint::Today,
        1 => DayHint::Yesterday,
        2..=6 => DayHint::ThisWeek,
        _ => DayHint::Older,
    }
}

/// Codes of an `open` that another try does not mend.
const FINAL_OPEN_CODES: &[&str] = &[
    "E_UNKNOWN_CHANNEL",
    "E_FORBIDDEN",
    "E_NOT_FOUND",
    "E_BAD_ID",
];

/// One mapping for both phones, first match wins: a timeline that cannot be shown, the last `open`'s failure, a wait to
/// be let back in, then the group's state as the desktop reads it.
fn page_state(
    s: &AppState,
    id: ChannelId,
    group: ChannelGroupState,
    timeline: Option<&Timeline>,
    page: Option<&Page>,
) -> ConversationState {
    use dilla_client::state::messages::TimelineUnavailable;
    if let Some(why) = s.messages.unavailable.get(&id) {
        return ConversationState::Failed {
            reason: match why {
                TimelineUnavailable::FeedRefused { .. } => FailReason::FeedRefused,
                TimelineUnavailable::FeedInvalid { .. } => FailReason::FeedInvalid,
            },
            code: why.code().to_owned(),
            // The desktop's words send the person to the server's admin: no Try again.
            can_retry: false,
        };
    }
    match page.and_then(|p| p.open_failure.as_deref()) {
        Some("E_NOT_MEMBER") => return ConversationState::NotAMember { rejoin: false },
        Some(code) => {
            return ConversationState::Failed {
                reason: FailReason::Open,
                code: code.to_owned(),
                can_retry: !FINAL_OPEN_CODES.contains(&code),
            };
        }
        None => {}
    }
    if s.messages.waiting.contains(&id) {
        return ConversationState::NotAMember { rejoin: true };
    }
    match group {
        // Held, but not read yet: still loading.
        ChannelGroupState::Active if timeline.is_none() => ConversationState::Joining,
        ChannelGroupState::Active => ConversationState::Ready,
        ChannelGroupState::None | ChannelGroupState::Joining | ChannelGroupState::Resync => {
            ConversationState::Joining
        }
        ChannelGroupState::NotMember => ConversationState::NotAMember { rejoin: false },
        ChannelGroupState::Unsupported => ConversationState::Unsupported,
    }
}

fn earlier(timeline: Option<&Timeline>, page: Option<&Page>) -> Earlier {
    match page {
        Some(p) if p.loading_earlier => Earlier::Loading,
        Some(p) if p.earlier_failed => Earlier::Failed,
        _ if timeline.is_some_and(|t| t.has_earlier) => Earlier::Idle,
        _ => Earlier::NoMore,
    }
}

/// The page of `id`, or `None` while the engine has none: no timeline, no `open` (`page`), nothing that says why not.
pub fn conversation(
    s: &AppState,
    id: ChannelId,
    offset_min: i32,
    page: Option<&Page>,
) -> Option<ConversationView> {
    let unavailable = s.messages.unavailable.contains_key(&id);
    let timeline = s.timelines.get(&id);
    if timeline.is_none() && page.is_none() && !unavailable {
        return None;
    }
    // What the store holds is never shown while a removal may be missing from it (the desktop's `unavailable`).
    let items: &[TimelineItem] = match timeline {
        Some(t) if !unavailable => &t.items,
        _ => &[],
    };
    let own = s.account.user_id;
    let channel = s.channel(id);
    let dm = s.dms.all().iter().find(|d| d.id == id);
    let community = channel.and_then(|c| s.communities.iter().find(|x| x.id == c.community_id));
    let marker = s
        .dividers
        .get(&DividerKey {
            channel: id,
            thread: None,
        })
        .copied();
    // The line of new messages stands before the first message of somebody else after the read marker.
    let new_from = marker.and_then(|m| {
        let first = items
            .iter()
            .find(|i| i.seq.is_some_and(|q| q > m) && !i.mine(own));
        first.map(|i| i.key.clone())
    });
    let waiting = s
        .messages
        .sending
        .iter()
        .filter(|w| w.channel == id && !unavailable)
        .map(|w| &w.item);
    let mut rows = Vec::new();
    let mut last: Option<(&TimelineItem, i64)> = None;
    let mut after_gap = false;
    for item in items.iter().chain(waiting) {
        // Messages that were not shared, or wait to be checked: one line of its own, and the next message begins a group.
        if item.is_history_gap() {
            rows.push(RowView::HistoryGap {
                key: item.key.clone(),
                unchecked: item.is_unchecked_history(),
            });
            after_gap = true;
            continue;
        }
        let at = ms(item.ts);
        let day = day_of(at, offset_min);
        let new_day = last.is_none_or(|(_, d)| d != day);
        if new_day {
            let start = day * DAY_MS - i64::from(offset_min) * 60_000;
            rows.push(RowView::Day {
                key: format!("day-{day}"),
                day_start_ms: start,
            });
        }
        let after_line = new_from.as_deref() == Some(item.key.as_str());
        let starts_group = new_day
            || std::mem::take(&mut after_gap)
            || after_line
            || item.reply.is_some()
            || last.is_none_or(|(before, _)| {
                before.sender_user != item.sender_user
                    || item.ts.saturating_sub(before.ts) > GROUP_GAP_S
            });
        rows.push(RowView::Message {
            message: message(s, item, own, starts_group, channel.map(|c| c.community_id)),
        });
        last = Some((item, day));
    }
    shared_below(&mut rows);
    let people = dm.map_or_else(Vec::new, |d| {
        d.members
            .iter()
            .filter(|m| Some(**m) != own)
            .map(|m| person(s, *m))
            .collect()
    });
    Some(ConversationView {
        id: id.hex(),
        is_dm: dm.is_some(),
        title: dm
            .map(|d| dm_title(s, d))
            .or_else(|| channel.map(|c| c.name.clone()))
            .unwrap_or_default(),
        server_id: community.map(|c| c.id.hex()),
        server_name: community.map(|c| c.name.clone()),
        people,
        // As the desktop reads it: the DM list's state for a DM, the channel list's for a channel. The page's own copy is not
        // kept up after a join (a DM made before this device came stayed Joining on it).
        state: page_state(
            s,
            id,
            dm.map(|d| d.group)
                .or_else(|| channel.map(|c| c.group))
                .or_else(|| timeline.map(|t| t.group))
                .unwrap_or_default(),
            timeline,
            page,
        ),
        earlier: if unavailable {
            Earlier::NoMore
        } else {
            earlier(timeline, page)
        },
        // The desktop's `empty_note`: a channel this client did not make; a DM has no such note.
        joined_later: dm.is_none() && !s.made_channels.contains(&id),
        rows,
        new_from_key: new_from,
    })
}

// ---- A body by the desktop's markdown

/// How a body is read: the conversation's community (for `<#id>`), and whether the message mentions this person.
struct Reading<'a> {
    s: &'a AppState,
    community: Option<dilla_client::state::CommunityId>,
    mentions_me: bool,
    spoilers: std::cell::Cell<u32>,
}

impl Reading<'_> {
    fn mention(&self, target: &str) -> (String, MentionView) {
        let me = self.s.account.user_id.is_some_and(|u| u.hex() == target);
        match target {
            "everyone" => (
                "@everyone".into(),
                MentionView::Everyone {
                    me: self.mentions_me,
                },
            ),
            "here" => (
                "@here".into(),
                MentionView::Here {
                    me: self.mentions_me,
                },
            ),
            _ => {
                let user = id16(target).map(UserId);
                let known = user.and_then(|u| member(self.s, u));
                match (known, me) {
                    (Some(m), _) => (
                        format!("@{}", dilla_client::features::members::member_name(m)),
                        MentionView::Person {
                            id: target.to_owned(),
                            me,
                        },
                    ),
                    (None, true) => (
                        format!("@{}", self.s.account.username),
                        MentionView::Person {
                            id: target.to_owned(),
                            me,
                        },
                    ),
                    (None, false) => (
                        format!("@{}", &target[..target.len().min(8)]),
                        MentionView::Unknown,
                    ),
                }
            }
        }
    }

    fn channel(&self, id: &str) -> (String, MentionView) {
        let name = dilla_client::features::notify::visible_channel_name(self.s, self.community, id);
        let listed = self
            .s
            .channels
            .iter()
            .any(|c| Some(c.community_id) == self.community && c.id.hex() == id);
        match name.filter(|_| listed) {
            Some(name) => (
                format!("#{name}"),
                MentionView::Channel {
                    id: Some(id.to_owned()),
                },
            ),
            None => ("#unknown".into(), MentionView::Channel { id: None }),
        }
    }

    /// The runs of inline trees, each under `style`.
    fn inline(
        &self,
        trees: &[dilla_client::features::markdown::Tree],
        style: &SpanView,
        out: &mut Vec<SpanView>,
    ) {
        use dilla_client::features::markdown::Tree;
        // Every text of the body without its bidi controls (`clean`): the runs, link words, labels, `shown`.
        let push = |out: &mut Vec<SpanView>, text: String, extra: SpanView| {
            let text = clean(&text);
            if !text.is_empty() {
                out.push(SpanView {
                    text,
                    shown: extra.shown.as_deref().map(clean),
                    ..extra
                });
            }
        };
        for t in trees {
            match t {
                Tree::Text(text) => push(out, text.clone(), style.clone()),
                Tree::Strong(c) => self.inline(
                    c,
                    &SpanView {
                        strong: true,
                        ..style.clone()
                    },
                    out,
                ),
                Tree::Em(c) => self.inline(
                    c,
                    &SpanView {
                        em: true,
                        ..style.clone()
                    },
                    out,
                ),
                Tree::Strike(c) => self.inline(
                    c,
                    &SpanView {
                        strike: true,
                        ..style.clone()
                    },
                    out,
                ),
                Tree::Quote(c) => self.inline(c, style, out),
                Tree::Spoiler(c) => {
                    let n = self.spoilers.get();
                    self.spoilers.set(n + 1);
                    self.inline(
                        c,
                        &SpanView {
                            spoiler: Some(n),
                            ..style.clone()
                        },
                        out,
                    );
                }
                Tree::Code(text) => push(
                    out,
                    text.clone(),
                    SpanView {
                        code: true,
                        ..style.clone()
                    },
                ),
                Tree::CodeBlock { text, .. } => {
                    push(
                        out,
                        text.clone(),
                        SpanView {
                            code: true,
                            ..style.clone()
                        },
                    );
                }
                Tree::Link { href, text } => {
                    push(
                        out,
                        text.clone(),
                        SpanView {
                            link: Some(href.clone()),
                            shown: Some(shown_link(href)),
                            ..style.clone()
                        },
                    );
                }
                Tree::NamedLink { href, text, host } => {
                    self.inline(
                        text,
                        &SpanView {
                            link: Some(href.clone()),
                            ..style.clone()
                        },
                        out,
                    );
                    push(
                        out,
                        format!(" ({host})"),
                        SpanView {
                            muted: true,
                            ..style.clone()
                        },
                    );
                }
                Tree::Ref(target) => {
                    let (label, m) = self.mention(target);
                    push(
                        out,
                        label,
                        SpanView {
                            mention: Some(m),
                            ..style.clone()
                        },
                    );
                }
                Tree::Channel(id) => {
                    let (label, m) = self.channel(id);
                    push(
                        out,
                        label,
                        SpanView {
                            mention: Some(m),
                            ..style.clone()
                        },
                    );
                }
                Tree::Emoji { name, id } => push(
                    out,
                    format!(":{name}:"),
                    SpanView {
                        emoji: Some(EmojiView {
                            name: name.clone(),
                            id: id.clone(),
                        }),
                        ..style.clone()
                    },
                ),
                Tree::Heading { children, .. } => self.inline(children, style, out),
                // A block inside an inline place (a list item's, a cell's) reads as its text.
                Tree::List { items, .. } => {
                    for item in items {
                        self.inline(&item.children, style, out);
                    }
                }
                Tree::Table { head, rows } => {
                    for cell in head.iter().chain(rows.iter().flatten()) {
                        self.inline(cell, style, out);
                    }
                }
            }
        }
    }

    fn spans(&self, trees: &[dilla_client::features::markdown::Tree]) -> Vec<SpanView> {
        let mut out = Vec::new();
        self.inline(trees, &SpanView::default(), &mut out);
        out
    }

    fn cell(&self, trees: &[dilla_client::features::markdown::Tree]) -> CellView {
        CellView {
            spans: self.spans(trees),
        }
    }

    /// The blocks of a parsed body: inline trees in a row make one text block.
    fn blocks(&self, trees: &[dilla_client::features::markdown::Tree]) -> Vec<BlockView> {
        use dilla_client::features::markdown::Tree;
        let mut out = Vec::new();
        let mut run: Vec<Tree> = Vec::new();
        let flush = |run: &mut Vec<Tree>, out: &mut Vec<BlockView>| {
            if !run.is_empty() {
                let spans = self.spans(run);
                if !spans.is_empty() {
                    out.push(BlockView::Text { spans });
                }
                run.clear();
            }
        };
        for t in trees {
            let block = match t {
                Tree::CodeBlock { text, lang } => BlockView::Code {
                    text: clean(text),
                    lang: lang.as_deref().map(clean),
                },
                Tree::Quote(c) => BlockView::Quote {
                    spans: self.spans(c),
                },
                Tree::Heading { level, children } => BlockView::Heading {
                    level: *level,
                    spans: self.spans(children),
                },
                Tree::List {
                    ordered,
                    start,
                    items,
                } => BlockView::ListBlock {
                    ordered: *ordered,
                    start: *start,
                    items: items
                        .iter()
                        .map(|i| ListItemView {
                            spans: self.spans(&i.children),
                            nested: i.nested.as_deref().and_then(|n| match n {
                                Tree::List {
                                    ordered,
                                    start,
                                    items,
                                } => Some(NestedListView {
                                    ordered: *ordered,
                                    start: *start,
                                    items: items.iter().map(|i| self.cell(&i.children)).collect(),
                                }),
                                _ => None,
                            }),
                        })
                        .collect(),
                },
                Tree::Table { head, rows } => BlockView::Table {
                    head: head.iter().map(|c| self.cell(c)).collect(),
                    rows: rows
                        .iter()
                        .map(|r| TableRowView {
                            cells: r.iter().map(|c| self.cell(c)).collect(),
                        })
                        .collect(),
                },
                inline => {
                    run.push(inline.clone());
                    continue;
                }
            };
            flush(&mut run, &mut out);
            out.push(block);
        }
        flush(&mut run, &mut out);
        out
    }
}

/// Round 5's `linkShownCharacters`: the most characters a bare link shows.
const LINK_SHOWN: usize = 40;
/// Round 5's `linkKeptCharacters`: what a longer one keeps before "…".
const LINK_KEPT: usize = 39;

/// A bare link as the phones show it: without "https://" and "www.", at most [`LINK_SHOWN`] characters, else its first
/// [`LINK_KEPT`] and "…"; the host is never cut (a longer host is shown whole, then "…" if more follows).
pub fn shown_link(href: &str) -> String {
    let rest = href.strip_prefix("https://").unwrap_or(href);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    if rest.chars().count() <= LINK_SHOWN {
        return rest.to_owned();
    }
    // The host: up to the path, the query or the fragment.
    let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = &rest[..host_end];
    if host.chars().count() >= LINK_KEPT {
        return if host_end < rest.len() {
            format!("{host}…")
        } else {
            host.to_owned()
        };
    }
    let kept: String = rest.chars().take(LINK_KEPT).collect();
    format!("{kept}…")
}

/// What "Copy text" copies of `body`: the desktop's rule (`copy_text_revealed`, Jonas's ruling of 2026-12-17), what is
/// shown. A spoiler not in `revealed` copies as `||spoiler||`, a revealed one as its text with its markers; a mention as
/// its name; a link as it is shown (a bare one whole, a named one with " (host)"); a code block's text; the blocks one a
/// line. The body's text is cleaned of bidi controls already.
pub fn copy_text(body: &[BlockView], revealed: &[u32]) -> String {
    fn runs(spans: &[SpanView], revealed: &[u32], out: &mut String) {
        let mut i = 0;
        while i < spans.len() {
            match spans[i].spoiler {
                Some(n) => {
                    let end = spans[i..]
                        .iter()
                        .position(|s| s.spoiler != Some(n))
                        .map_or(spans.len(), |p| i + p);
                    out.push_str("||");
                    if revealed.contains(&n) {
                        spans[i..end].iter().for_each(|s| out.push_str(&s.text));
                    } else {
                        out.push_str("spoiler");
                    }
                    out.push_str("||");
                    i = end;
                }
                None => {
                    out.push_str(&spans[i].text);
                    i += 1;
                }
            }
        }
    }
    let line = |spans: &[SpanView]| {
        let mut out = String::new();
        runs(spans, revealed, &mut out);
        out
    };
    let mut lines: Vec<String> = Vec::new();
    for block in body {
        match block {
            BlockView::Text { spans }
            | BlockView::Quote { spans }
            | BlockView::Heading { spans, .. } => {
                lines.push(line(spans).trim_end_matches('\n').to_owned());
            }
            BlockView::Code { text, .. } => lines.push(text.clone()),
            BlockView::ListBlock { items, .. } => {
                for item in items {
                    lines.push(line(&item.spans));
                    if let Some(nested) = &item.nested {
                        lines.extend(nested.items.iter().map(|c| line(&c.spans)));
                    }
                }
            }
            BlockView::Table { head, rows } => {
                let row = |cells: &[CellView]| {
                    cells
                        .iter()
                        .map(|c| line(&c.spans))
                        .collect::<Vec<_>>()
                        .join(" | ")
                };
                lines.push(row(head));
                lines.extend(rows.iter().map(|r| row(&r.cells)));
            }
        }
    }
    lines.join("\n")
}

/// A body's text without its bidi controls ("Trojan source"): the desktop's own `unbidi`. The parse removes them from every
/// body already; a phone's text engine reorders, so every text the body carries to the phones is cleaned again here, code
/// included, for drawing and for copying.
fn clean(text: &str) -> String {
    dilla_client::features::markdown::unbidi(text)
}

/// `body` as the desktop's markdown reads it, its mentions and channels as the desktop names them.
fn body_of(
    s: &AppState,
    body: &str,
    community: Option<dilla_client::state::CommunityId>,
    mentions_me: bool,
) -> Vec<BlockView> {
    let parsed = dilla_client::features::markdown::parse(body);
    Reading {
        s,
        community,
        mentions_me,
        spoilers: std::cell::Cell::new(0),
    }
    .blocks(&parsed.tree)
}

/// "Shared by {name}" under each run of one sharer within a group: on the run's last message, never one per message.
fn shared_below(rows: &mut [RowView]) {
    let sharer = |m: &MessageView| match &m.origin {
        Origin::Shared { by: Some(p) } => Some(p.clone()),
        _ => None,
    };
    let messages: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter_map(|(n, r)| matches!(r, RowView::Message { .. }).then_some(n))
        .collect();
    for (k, &n) in messages.iter().enumerate() {
        let RowView::Message { message } = &rows[n] else {
            continue;
        };
        let Some(by) = sharer(message) else {
            continue;
        };
        // The run goes on when the next message is next to it, in the same group and shared by the same member.
        let goes_on = messages.get(k + 1).is_some_and(|&next| {
            next == n + 1
                && matches!(&rows[next], RowView::Message { message: m }
                    if !m.starts_group && sharer(m).is_some_and(|p| p.id == by.id))
        });
        if !goes_on && let RowView::Message { message } = &mut rows[n] {
            message.shared_below = Some(by);
        }
    }
}

fn message(
    s: &AppState,
    i: &TimelineItem,
    own: Option<UserId>,
    starts_group: bool,
    community: Option<dilla_client::state::CommunityId>,
) -> MessageView {
    let state = message_state(i);
    MessageView {
        key: i.key.clone(),
        id: i.msg_id.map(|m| m.hex()),
        seq: i.seq,
        author: i.sender_user.map(|u| person(s, u)),
        own: i.mine(own),
        from_this_phone: i.own && matches!(state, MessageState::Sending | MessageState::Failed),
        at_ms: ms(i.ts),
        text: i.body.clone(),
        body: body_of(s, &i.body, community, i.mention),
        state,
        failure: (state == MessageState::Failed && !i.reason.is_empty()).then(|| i.reason.clone()),
        edited: i.edited,
        starts_group,
        reply: i.reply.as_ref().map(|r| {
            // Stricter than the desktop (it gets the rule in alpha.53): a quote must not show a blocked person's words.
            let blocked = r.sender_user.is_some_and(|u| s.blocked.contains(&u));
            ReplyView {
                id: r.msg_id.hex(),
                state: match r.state {
                    dilla_client::state::messages::Quoted::Shown => ReplyState::There,
                    dilla_client::state::messages::Quoted::Gone(_) => ReplyState::Deleted,
                    dilla_client::state::messages::Quoted::Missing => ReplyState::Missing,
                },
                author: r.sender_user.map(|u| person(s, u)),
                excerpt: if blocked {
                    String::new()
                } else {
                    excerpt(&r.excerpt)
                },
                blocked,
                mine: own.is_some_and(|me| r.sender_user == Some(me)),
            }
        }),
        reactions: i
            .reactions
            .iter()
            .map(|r| ReactionView {
                emoji: r.emoji.clone(),
                count: r.count,
                mine: r.mine,
            })
            .collect(),
        mentions_me: i.mention,
        has_files: !i.attachments.is_empty(),
        origin: match i.provenance {
            Provenance::Live => Origin::Live,
            Provenance::Archive => Origin::Archive,
            Provenance::Shared { .. } => Origin::Shared {
                by: i.shared_by().map(|u| person(s, u)),
            },
        },
        shared_below: None,
        removal_unchecked: i.is_unverified_removal(),
        blocked: from_blocked(s, i),
    }
}

#[cfg(test)]
mod tests;
