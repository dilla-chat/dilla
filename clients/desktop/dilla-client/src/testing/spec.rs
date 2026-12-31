//! The screen fixture: one parity state, in a JSON file.
//!
//! ```text
//! clients/desktop/parity/fixtures/<area>/<state>[-b].json    this schema
//! clients/desktop/parity/references/<os>/<area>/<state>[-b]-2x.png    the web client's frame of it
//! clients/desktop/parity/references/<os>/<area>/<state>[-b].shot.json    what the web shooter resolved (optional)
//! ```
//!
//! The GPUI side (`dilla-desktop`'s automation build) draws the [`WorldSpec`] without a network and the driver replays
//! the steps' `gpui` ids. UI code never carries fixture content: the file holds all of it.
//!
//! "The web shooter" and "the parity world", here and in the fixture code, are the tools that shot the web client's
//! frames: a real dillad seeded with the world, and a Chromium that replayed the steps' `web` selectors. Both were
//! removed after the web client; the frames that are left are frozen (`parity/references/linux/README.md`).
//!
//! Everything is named by short local ids (`ada`, `midgard`, `midgard/general`). [`WorldSpec::ids`] derives a stable
//! 16-byte id for each, so the app and the harness can log the same world ([`ScreenFixture::fixture_line`]). A real dillad
//! hands out ids of its own: the web shooter wrote them, and the host-clock shift the shot ran under, into the reference's
//! [`Shot`] sidecar.
//!
//! The file is strict (`deny_unknown_fields`): a typo is an error, not a silently ignored field.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// One parity state.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenFixture {
    /// `<area>/<state>[-b]`: the fixture's path under `fixtures/` and its reference's under `references/<os>/`.
    pub name: String,
    /// The window, logical px; shot at scale 2.
    pub window: (u32, u32),
    /// Who and what exists.
    pub world: WorldSpec,
    /// The person whose device is shot.
    pub viewer: String,
    /// A `router.ts` path. `{server}`, `{server/channel}` and `{dm/<id>}` stand for the hex ids of those entities.
    pub route: String,
    /// The frozen "now", unix seconds.
    pub clock: u64,
    /// Where the viewer's account stands: `ready` draws the app's own screens, any other phase draws what a device in
    /// that phase sees (`/welcome` is the sign-in screen of a device with no account).
    #[serde(default)]
    pub phase: Phase,
    /// The density the screen is drawn at (Task 19b: the web shooter sets `data-density` on the document root, the GPUI
    /// window takes it); regular when absent.
    #[serde(default)]
    pub density: FixtureDensity,
    /// The same actions on both sides, in order.
    #[serde(default)]
    pub steps: Vec<Step>,
    /// What the settings screen is in the middle of, as a GPUI-only fixture holds it (settings redesign Task 22b,
    /// `docs/design/settings-redesign/shots/states.png`); none is a settled screen. The web shooter has no counterpart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<SettingsStateSpec>,
    /// Who of the servers is there has not been read, as a GPUI-only fixture holds it (the member list's own states).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub members_read: Option<MembersRead>,
}

/// How far the read of a server's people came (GPUI-only).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MembersRead {
    /// It is under way.
    Loading,
    /// It failed, and so does every other.
    Failed,
}

/// A settings screen caught mid-way (GPUI-only): a read still on its way, or writes that are refused.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SettingsStateSpec {
    /// The reads that have not answered when the frame is taken (the states sheet's "Loading" cell).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loading: Vec<SettingsRead>,
    /// Every write of the Voice & audio section is refused, as a device's prefs that cannot be written are (the sheet's
    /// "A change that did not save" cell: a step then changes a row, which snaps back and offers Try again).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub refuse_voice_writes: bool,
}

/// A settings read a fixture can hold open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingsRead {
    /// You › Devices & sync: the account's device list.
    Devices,
}

/// A fixture's density: the three steps of the web's stylesheet (`[data-density]`, tokens.ts `densities`). The web's
/// setting admits only `compact` and `regular`; `cozy` is reachable here so its step can be drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FixtureDensity {
    Compact,
    #[default]
    Regular,
    Cozy,
}

/// The account phase of the viewer's device (`AccountPhase`, narrowed to what a fixture draws).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// No account on this device yet: the welcome and sign-in screens.
    SignedOut,
    #[default]
    Ready,
    FactorSetup,
    /// The instance no longer accepts this device (Boot.tsx `revoked`): the world removes the viewer's device after
    /// the history, and the device starts again.
    Revoked,
    VersionRefused,
    /// The key that opens this device's store is gone (Boot.tsx `store-lost`): the browser's key wrapper is deleted, and
    /// the device starts again.
    StoreLost,
    /// The instance said that the account was deleted. GPUI fixtures only.
    AccountDeleted,
}

/// One action of a fixture, replayed on both sides.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    /// `web`: a Playwright selector (`css=` / `text=` / `role=`; a leading `if:` clicks only when the element is there);
    /// `gpui`: an automation element id. `-` on either side is a step with no counterpart there (the web side closes a
    /// pane the GPUI screen does not have yet).
    Click {
        web: String,
        gpui: String,
    },
    Hover {
        web: String,
        gpui: String,
    },
    /// A named key or chord (`enter`, `tab`, `shift-tab`, `escape`, `up`, `ctrl-k`, `ctrl-shift-m`, ...).
    Key {
        chord: String,
    },
    /// Clicks the element, then types `text`.
    Type {
        web: String,
        gpui: String,
        text: String,
    },
    /// Waits until the screen is idle (no pending work, no animation, fonts loaded).
    Settle,
    /// A file of `bytes` zero bytes named `name` is attached to the open conversation's composer: the web shooter's
    /// `setInputFiles` on the hidden file input `web`; the app's counterpart is the automation command `attach <name> <bytes>`
    /// (the tray's card and the toast a file over the cap gets, `Shell::simulate_attach`). `name` has no whitespace or path
    /// separator.
    Attach {
        web: String,
        name: String,
        bytes: u64,
    },
    /// The device loses its network (the web shooter's `context.setOffline(true)`, then settle); the GPUI side's counterpart
    /// is the automation command `connection reconnecting`. The screen then shows the link banner ("Offline. Reconnecting…").
    Offline,
}

/// People, servers, channels, messages, DMs, roles, calls and who is typing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorldSpec {
    #[serde(default)]
    pub people: Vec<PersonSpec>,
    #[serde(default)]
    pub servers: Vec<ServerSpec>,
    /// Every message of every channel and DM, oldest first within its channel.
    #[serde(default)]
    pub messages: Vec<MessageSpec>,
    #[serde(default)]
    pub dms: Vec<DmSpec>,
    /// Who is in which voice channel or DM call.
    #[serde(default)]
    pub calls: Vec<CallSpec>,
    /// Who is typing where when the frame is taken (Task 34). The web shooter sends each as the op 49 typing frame dillad
    /// relays, just before the frame; the GPUI side holds a typing row that outlasts the frozen clock.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub typing: Vec<TypingSpec>,
    /// Where the viewer's read markers stood when a view opened (batch 4: the "new messages" divider's place, and a thread's
    /// unread count). The GPUI side only; the web shooter has no counterpart.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub read: Vec<ReadSpec>,
    /// The people the viewer blocked on this device (batch 4). The GPUI side only; the web shooter has no counterpart.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked: Vec<String>,
    /// The viewer runs the host. The GPUI side only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub host_admin: bool,
    /// The host can remove single files. The GPUI side only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub file_removals: bool,
    /// The [`crate::features::moderation::Evidence`] that every removal here ends with, by its name; it is refused as not
    /// allowed with `Refused`, and nothing is sent when absent. `Sending`: the reason is on its way for good. `NoLog`: no
    /// server keeps one. `Unconfirmed`: none either, and the end is not known. `Kept`: files of it stay. `Changed`: the
    /// message was edited meanwhile. `ShownElsewhere`: another message shows the file. The GPUI side only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removal: Option<String>,
    /// How the host takes a report of a message here. The GPUI side only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<ReportSpec>,
    /// The host's queue of reports. The GPUI side only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue: Option<QueueSpec>,
    /// The reasons of the manual cases in the moderation log, a minute apart. The GPUI side only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cases: Vec<String>,
}

/// The reports a host answers with.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct QueueSpec {
    /// The code every answer of the host fails with, or `wait`: it never answers.
    pub fails: Option<String>,
    /// The same for every change of a report.
    pub changes_fail: Option<String>,
    /// Newest first; answered a hundred at a time.
    pub reports: Vec<QueuedSpec>,
    /// The reports are all of this many, over and over.
    pub times: Option<usize>,
}

/// One report of [`QueueSpec`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct QueuedSpec {
    /// Who filed it; absent: somebody who has left.
    pub by: Option<String>,
    /// Unix seconds.
    pub at: u64,
    /// Absent: it does not read as a message.
    pub body: Option<String>,
    /// The host's word for its finding; `verified` when absent.
    pub finding: Option<String>,
    /// 0 open, 1 resolved, 2 dismissed.
    pub status: u64,
    /// The name of the channel this device shows it in; absent: it is not in that conversation.
    pub shown: Option<String>,
    /// It was removed there since.
    pub removed: bool,
    /// It was edited there since.
    pub edited: bool,
    /// The names of its files, each with what fetching it fails with after a `|`.
    pub files: Vec<String>,
    pub link: bool,
    /// It answers a message, in a thread.
    pub answers: bool,
    /// The author, channel and server, in the host's words.
    pub place: Option<[String; 3]>,
}

/// How a report of a message ends in a drawn world.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReportSpec {
    /// The [`crate::features::reports::Filing`] of each press by its name, with spaces between; the last one is that of
    /// every later press. It never ends when absent.
    #[serde(default)]
    pub ends: Option<String>,
    /// When the viewer first reported the message, in unix seconds.
    #[serde(default)]
    pub earlier: Option<u64>,
    /// The host withholds a report from the admin it is about.
    #[serde(default)]
    pub withholds: bool,
}

/// A read marker: everything after the message `after` is unread.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReadSpec {
    /// `<server>/<channel>` or `dm/<dm id>`.
    pub channel: String,
    /// The key of a thread's root message; none: the channel's top level.
    #[serde(default)]
    pub thread: Option<String>,
    /// The key of the last message read (a thread's reply when `thread` is set).
    pub after: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PersonSpec {
    pub id: String,
    /// The account name; the id when absent.
    #[serde(default)]
    pub username: Option<String>,
    pub display: String,
    /// A Bot account (member kind 1).
    #[serde(default)]
    pub bot: bool,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub bio: String,
    /// A profile picture, by the generated pattern's name ([`PICTURE_PATTERNS`]). GPUI fixtures only: the host's world sets
    /// no pictures, and a Bot never shows one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    /// Their presence, for a GPUI-only fixture. Absent, the viewer and a running Bot are idle and everyone else offline,
    /// as in the parity world.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presence: Option<PresenceSpec>,
    /// The person wrote the world's messages and is gone since: no member list has them. GPUI fixtures only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gone: Option<Gone>,
}

/// A person's presence in a GPUI-only fixture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PresenceSpec {
    Online,
    Idle,
    Dnd,
    Offline,
}

/// How a [`PersonSpec`] is gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Gone {
    /// Out of every server; the account is there.
    Left,
    /// The account is deleted: the instance marks it in the DMs.
    Deleted,
}

/// The patterns a fixture's `avatar` and `icon` may name: each is made in code (`dilla-desktop`'s `fixture::avatars`), so no
/// image file travels with a fixture. The last is an animation (a GIF's frames); a fixture draws its first frame under Reduce
/// Motion.
pub const PICTURE_PATTERNS: [&str; 3] = ["stripes", "sunset", "rings-animated"];

impl PersonSpec {
    pub fn username(&self) -> &str {
        self.username.as_deref().unwrap_or(&self.id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ServerSpec {
    pub id: String,
    pub name: String,
    pub owner: String,
    /// Every member, the owner included.
    pub members: Vec<String>,
    #[serde(default)]
    pub roles: Vec<RoleSpec>,
    /// In creation order; the world makes `general` itself, so a seeded server lists a text channel `general`.
    pub channels: Vec<ChannelSpec>,
    /// The server's bans, each made once the members have joined (the banned person leaves the member list).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bans: Vec<BanSpec>,
    /// The server's managed Bot: enabled with these capabilities, and its Bot channels. A world with one needs the
    /// host's Bot (the web shooter's), and a GPUI fixture draws the installation as ready.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot: Option<BotSpec>,
    /// The members listed away under the server's AFK channel (its AFK snapshot's away roster).
    /// GPUI fixtures only: the host's world does not make anyone away.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub away: Vec<String>,
    /// The server's releases channel setting as a GPUI fixture holds it; none is a server whose instance runs no releases
    /// feed (the setting reads off and unavailable). GPUI fixtures only: the host's world does not set it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub releases: Option<ReleasesSpec>,
    /// The server's icon, by the generated pattern's name ([`PICTURE_PATTERNS`]). GPUI fixtures only: the host's world sets
    /// none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Wire 10: the server's custom emoji, in the catalog's order, each drawn from a generated pattern
    /// ([`PICTURE_PATTERNS`]). GPUI fixtures only: the host's world adds none. A body or a reaction names one as
    /// `<:name:{emoji:<server>/<name>}>` ([`expand_emoji`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub emoji: Vec<EmojiSpec>,
}

/// One custom emoji of a server (see [`ServerSpec::emoji`]).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EmojiSpec {
    /// The emoji's name: 2 to 32 of `[A-Za-z0-9_]`, unique in the server (case-folded).
    pub name: String,
    /// The generated picture ([`PICTURE_PATTERNS`]); `rings-animated` is an animated emoji.
    pub pattern: String,
}

/// A server's releases channel setting (see [`ServerSpec::releases`]).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ReleasesSpec {
    pub enabled: bool,
    /// The id of the server's text channel the setting points at.
    #[serde(default)]
    pub channel: Option<String>,
    /// `available`, `unavailable` or `noBot`.
    pub availability: String,
}

/// The capability names a [`BotSpec`] may list and the bits they set (`host::bot::cap`, internal/api/bot_installations.go
/// `botCap*`).
pub const BOT_CAPABILITIES: [(&str, u64); 10] = [
    ("music", 1),
    ("welcome", 1 << 1),
    ("roles", 1 << 2),
    ("announcements", 1 << 3),
    ("warnings", 1 << 4),
    ("removal", 1 << 5),
    ("kick", 1 << 6),
    ("ban", 1 << 7),
    ("polls", 1 << 8),
    ("reminders", 1 << 9),
];

/// A server's Bot (decision D9): the installation is ready with `capabilities`, and each of `bot_channels` is marked a Bot
/// channel.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct BotSpec {
    /// Names of [`BOT_CAPABILITIES`].
    pub capabilities: Vec<String>,
    /// Ids of the server's text channels.
    pub bot_channels: Vec<String>,
    /// The Bot's music player in one of the server's voice channels, as a GPUI fixture holds it (Task 35): the web has no
    /// reference of it, so a world with one is a GPUI-only fixture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub music: Option<MusicSpec>,
    /// The installation's state as the Bot page reads it (0 pending .. 3 ready, 4 disabled, 5 failed), for a GPUI-only
    /// fixture of a Bot that is not ready (settings redesign Task 22); none is a ready Bot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation_state: Option<u8>,
}

/// One player snapshot of a GPUI-only fixture: the voice channel it is read from and what it holds. Its clock is stopped,
/// so the playhead stays at `position_ms`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct MusicSpec {
    /// A voice channel of the server.
    pub channel: String,
    /// The track playing; none for an idle player.
    #[serde(default)]
    pub track: Option<TrackSpec>,
    /// The tracks up next.
    #[serde(default)]
    pub queue: Vec<TrackSpec>,
    #[serde(default)]
    pub position_ms: u64,
    pub volume: u8,
    #[serde(default)]
    pub paused: bool,
    /// The viewer may control playback.
    #[serde(default)]
    pub can_control: bool,
}

/// A track of a [`MusicSpec`].
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct TrackSpec {
    /// The queue item's id, 32 lower-case hex digits (what a "started music" message's marker names).
    pub id: String,
    pub title: String,
    pub artist: String,
    pub duration_ms: u64,
    /// The person who asked for it.
    #[serde(default)]
    pub requester: Option<String>,
}

impl BotSpec {
    /// The capability bits the names set (an unknown name adds none: [`WorldSpec::validate`] refuses it).
    pub fn capability_bits(&self) -> u64 {
        self.capabilities
            .iter()
            .filter_map(|n| BOT_CAPABILITIES.iter().find(|(name, _)| name == n))
            .fold(0, |bits, (_, bit)| bits | bit)
    }
}

/// One ban of a server: `user` banned by `by` (a member who may ban them), for `hours` from the frame's clock, or for
/// ever without them.
#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BanSpec {
    pub user: String,
    pub by: String,
    pub reason: String,
    #[serde(default)]
    pub hours: Option<u32>,
}

/// Moderation content never reaches Debug output: who banned whom, and why, are left out.
impl std::fmt::Debug for BanSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BanSpec")
            .field("hours", &self.hours)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RoleSpec {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub colour: Option<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub members: Vec<String>,
    /// Its members have a section of their own in the members list: the web's world has no such role, so a world with one
    /// is a GPUI-only fixture.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hoist: bool,
    /// The community approves the role for self-service, as a GPUI fixture holds it (Task 29: `/rolepanel create` offers
    /// the approved roles): the web's world approves none, so a world with one is a GPUI-only fixture.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub self_service: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelKind {
    Text,
    Voice,
    Category,
}

impl ChannelKind {
    /// The wire's channel kind: 0 text, 1 voice, 2 category.
    pub fn wire(self) -> u8 {
        match self {
            Self::Text => 0,
            Self::Voice => 1,
            Self::Category => 2,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelSpec {
    pub id: String,
    pub kind: ChannelKind,
    pub name: String,
    #[serde(default)]
    pub topic: String,
    /// The id of the category this channel sits in.
    #[serde(default)]
    pub parent: Option<String>,
    /// The channel's sort position, 0 when absent: what a channel made without a position has (the web client then
    /// sorts equal positions by id, which is why a shot records the real ids).
    #[serde(default)]
    pub position: Option<u32>,
    /// Made by the server itself (the AFK channel), so a seeded world does not make it.
    #[serde(default)]
    pub system: bool,
    #[serde(default)]
    pub slowmode: u32,
    /// `@everyone` is denied viewing it (a GPUI-only fixture: the channel list draws its lock). The web's world makes
    /// no channel private, so a fixture with this set has no web reference.
    #[serde(default)]
    pub private: bool,
    /// The ids of the server's roles a private channel admits: each has an overwrite allowing it to view the channel.
    #[serde(default)]
    pub allow_roles: Vec<String>,
    /// The people (ids of `people`) a channel admits by name: each has a member overwrite allowing it to view the channel
    /// (a GPUI-only fixture, the access picker's person chips).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow_people: Vec<String>,
    /// The ids of the server's roles denied viewing the channel: the access picker's Except row (a GPUI-only fixture).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deny_roles: Vec<String>,
    /// Part C wave 4: the text channel's history depth for new members as read (-1 all, 0 off, 7 or 30 days); absent,
    /// not read (a GPUI-only fixture: the web's world sets none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_days: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MessageSpec {
    /// Unique in the fixture; `reply_to` and `thread_of` name it.
    pub key: String,
    /// `<server>/<channel>` or `dm/<dm id>`.
    pub channel: String,
    pub sender: String,
    /// Unix seconds.
    pub ts: u64,
    pub body: String,
    #[serde(default)]
    pub edited: bool,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub reply_to: Option<String>,
    /// The key of the message whose thread this one belongs to.
    #[serde(default)]
    pub thread_of: Option<String>,
    #[serde(default)]
    pub reactions: Vec<ReactionSpec>,
    #[serde(default)]
    pub attachments: Vec<AttachmentSpec>,
    #[serde(default)]
    pub poll: Option<PollSpec>,
    /// Part C wave 4: the person who shared this row with the viewer (provenance "shared"); live when absent.
    #[serde(default)]
    pub shared_by: Option<String>,
    /// The row came back from the viewer's history backup.
    #[serde(default)]
    pub restored: bool,
    /// Part C wave 4: the history gap marker the core puts where a shared range left rows out; `sender` and `body` are
    /// then only placeholders (the marker has neither).
    #[serde(default)]
    pub gap: bool,
    /// The message was deleted: the core's `deleted` row, with no body. A thread root can be one.
    #[serde(default)]
    pub deleted: bool,
    /// Who deleted it, when it was not its author: `moderator`, or `unchecked` when that could not be checked. The GPUI side only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_by: Option<String>,
    /// Wire 10: the link previews its sender's app made (at most two), as they ride in the envelope. GPUI fixtures only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub previews: Vec<PreviewSpec>,
}

/// One link preview of a message (see [`MessageSpec::previews`]).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewSpec {
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// The card's picture, by generated pattern ([`PICTURE_PATTERNS`]), drawn as a JPEG; none when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

/// Replaces each `{emoji:<server>/<name>}` in `text` (a fixture's body or reaction) with the 32 lower-case hex digits of
/// that emoji's id, as a `<:name:id>` token carries it. A name the server does not list still gets its derived id: the
/// token of an emoji that was removed. Anything else is left as written.
pub fn expand_emoji(text: &str) -> String {
    const OPEN: &str = "{emoji:";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(OPEN) {
        out.push_str(&rest[..at]);
        let after = &rest[at + OPEN.len()..];
        match after.find('}') {
            Some(end) => {
                out.push_str(&hex(&derive_id("emoji", &after[..end])));
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[at..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReactionSpec {
    pub emoji: String,
    pub by: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AttachmentSpec {
    pub name: String,
    pub mime: String,
    pub size: u64,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    /// `removed` by a moderator, `unchecked` by whom, or `hidden` as nobody could check; it is there when absent. The GPUI
    /// side only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gone: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PollSpec {
    pub question: String,
    pub options: Vec<String>,
    /// `(option index, voter)` pairs.
    #[serde(default)]
    pub votes: Vec<VoteSpec>,
    #[serde(default)]
    pub closed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VoteSpec {
    pub option: usize,
    pub by: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DmSpec {
    pub id: String,
    /// Two people for a DM, more for a group.
    pub members: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CallSpec {
    /// A voice channel (`<server>/<channel>`) or a DM (`dm/<id>`).
    pub channel: String,
    pub participants: Vec<ParticipantSpec>,
    /// The call is paused: its error stands. The GPUI side only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paused: bool,
    /// The chat of the viewer's call. The GPUI side only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chat: Vec<ChatLineSpec>,
    /// Others were in the viewer's call first.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub joined_late: bool,
}

/// One line of a call's chat.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ChatLineSpec {
    pub person: String,
    pub text: String,
    /// Unix seconds.
    pub ts: u64,
    #[serde(default)]
    pub state: ChatLineState,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatLineState {
    #[default]
    Sent,
    Pending,
    Failed,
    /// Failed, and the instance may have it all the same.
    Unsure,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ParticipantSpec {
    pub person: String,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub deafened: bool,
    #[serde(default)]
    pub sharing: bool,
    /// A moderator's server mute (1), deafen (2) or both (3) on this person in the call's community
    /// (`voice.moderation`, batch 4 Task 14); not their own mute.
    #[serde(default)]
    pub moderated: u8,
}

/// One person typing in a text channel (`<server>/<channel>`) or a DM (`dm/<id>`). Never the viewer: the indicator names
/// the others ([`ScreenFixture::validate`]).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TypingSpec {
    pub person: String,
    pub channel: String,
}

/// What seeding a fixture's world needs (`ScreenFixture::seed_plan`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeedPlan {
    /// People who run a headless client, the viewer first.
    pub clients: Vec<String>,
    /// `<server>/<channel>` paths the browser opens, the route's own last.
    pub visit: Vec<String>,
}

/// What the web shooter resolved when it shot a reference, next to the PNG: `<state>[-b].shot.json`.
///
/// A real dillad stamps messages with its own clock, which only moves forward from the moment it starts. The shooter
/// therefore lifts the whole fixture by `shift` seconds (every message's `ts`, and the browser's "now") and records it
/// here, so the GPUI side draws the same instants. `digest` is the SHA-256 of the fixture file the shot was made from:
/// a reference shot from another version of the fixture is stale and the comparison refuses it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Shot {
    pub digest: String,
    /// Seconds added to every `ts` and to `clock`.
    #[serde(default)]
    pub shift: u64,
    /// Written by hand from the data of an earlier shot, not by the shooter.
    #[serde(default)]
    pub hand_migrated: bool,
    /// The ids the real dillad gave each local id (`kind:name`, 32 lower-case hex digits). They replace the derived ids on
    /// the GPUI side and in the fixture line, because the web client sorts equal positions by id. A key that is not in the
    /// fixture's world, or a value that is not an id, is refused ([`ScreenFixture::effective_ids`]).
    #[serde(default)]
    pub ids: BTreeMap<String, String>,
}

/// Why a fixture is refused.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SpecError {
    #[error("not valid fixture JSON: {0}")]
    Json(String),
    #[error("{0}")]
    Invalid(String),
}

fn invalid<T>(why: impl Into<String>) -> Result<T, SpecError> {
    Err(SpecError::Invalid(why.into()))
}

/// Lower-case hex of `bytes`.
pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// The 16 bytes of 32 lower-case hex digits (a strict reading: no sign, no case folding), or `None`.
pub fn unhex16(text: &str) -> Option<[u8; 16]> {
    if text.len() != 32 || !text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// The SHA-256 of `bytes`, hex: the digest both shooters log for a fixture file.
pub fn digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// The stable id of the entity `local` of `kind` (`person`, `server`, `channel`, `dm`, `message`, `role`): the first 16
/// bytes of SHA-256 over `dilla-parity/1\0<kind>\0<local>`.
pub fn derive_id(kind: &str, local: &str) -> [u8; 16] {
    let mut hasher = Sha256::new();
    hasher.update(b"dilla-parity/1\0");
    hasher.update(kind.as_bytes());
    hasher.update([0]);
    hasher.update(local.as_bytes());
    let full = hasher.finalize();
    let mut out = [0u8; 16];
    out.copy_from_slice(&full[..16]);
    out
}

/// The grammar of a key chord: `-`-joined modifiers (`ctrl`, `alt`, `shift`, `fn`, `secondary`) and one key, which is a
/// name, a letter, a digit or one of `, . / ; ' [ ] \ - = \``. `-` itself is written `minus`.
pub fn validate_chord(chord: &str) -> Result<(), SpecError> {
    const NAMED: [&str; 24] = [
        "enter",
        "tab",
        "escape",
        "backspace",
        "delete",
        "space",
        "up",
        "down",
        "left",
        "right",
        "home",
        "end",
        "pageup",
        "pagedown",
        "minus",
        "comma",
        "period",
        "slash",
        "semicolon",
        "quote",
        "backslash",
        "equals",
        "backtick",
        "insert",
    ];
    let parts: Vec<&str> = chord.split('-').collect();
    let (key, modifiers) = match parts.split_last() {
        Some((key, modifiers)) if !key.is_empty() => (*key, modifiers),
        _ => return invalid(format!("`{chord}` is not a key chord")),
    };
    for m in modifiers {
        if !matches!(*m, "ctrl" | "alt" | "shift" | "fn" | "secondary") {
            return invalid(format!("`{chord}`: `{m}` is not a modifier"));
        }
    }
    let function_key = key
        .strip_prefix('f')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=12).contains(&n));
    let single = key.chars().count() == 1
        && key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    if NAMED.contains(&key) || function_key || single {
        Ok(())
    } else {
        invalid(format!("`{chord}`: `{key}` is not a key name"))
    }
}

impl ScreenFixture {
    pub fn parse(text: &str) -> Result<Self, SpecError> {
        let fixture: Self =
            serde_json::from_str(text).map_err(|e| SpecError::Json(e.to_string()))?;
        fixture.validate()?;
        Ok(fixture)
    }

    /// Every id of the world, by `kind:local`.
    pub fn ids(&self) -> BTreeMap<String, [u8; 16]> {
        self.world.ids()
    }

    /// The line both shooters log for a fixture: `fixture <name> <digest of the file> <kind:local=hex;...>`. The web
    /// shooter's `--check` and the GPUI driver's `fixture` command print the same line for the same file.
    pub fn fixture_line(&self, file_digest: &str) -> String {
        self.fixture_line_with(file_digest, &self.ids())
    }

    /// [`Self::fixture_line`] with the ids both sides use (see [`Self::effective_ids`]).
    pub fn fixture_line_with(&self, file_digest: &str, ids: &BTreeMap<String, [u8; 16]>) -> String {
        format!("fixture {} {} {}", self.name, file_digest, ids_line(ids))
    }

    /// The derived ids, replaced by the ones a shot recorded. Refuses an id that is not 32 lower-case hex digits and a key
    /// that names nothing in the world.
    pub fn effective_ids(
        &self,
        shot: Option<&Shot>,
    ) -> Result<BTreeMap<String, [u8; 16]>, SpecError> {
        let mut ids = self.ids();
        for (key, value) in shot.map(|s| &s.ids).into_iter().flatten() {
            let Some(slot) = ids.get_mut(key) else {
                return invalid(format!("sidecar id `{key}` is not in the fixture's world"));
            };
            let Some(id) = unhex16(value) else {
                return invalid(format!(
                    "sidecar id `{key}`: `{value}` is not 32 lower-case hex digits"
                ));
            };
            *slot = id;
        }
        Ok(ids)
    }

    /// The route with its `{...}` placeholders replaced by hex ids.
    pub fn resolved_route(&self) -> Result<String, SpecError> {
        self.resolved_route_with(derive_id)
    }

    /// [`Self::resolved_route`] with the id of each `(kind, local)` supplied by `id_of` (the ids a shot recorded).
    pub fn resolved_route_with(
        &self,
        id_of: impl Fn(&str, &str) -> [u8; 16],
    ) -> Result<String, SpecError> {
        let known = self.ids();
        let mut out = String::new();
        let mut rest = self.route.as_str();
        while let Some(open) = rest.find('{') {
            out.push_str(&rest[..open]);
            let Some(close) = rest[open..].find('}') else {
                return invalid(format!("route `{}`: an unclosed `{{`", self.route));
            };
            let name = &rest[open + 1..open + close];
            let (kind, local) = if let Some(dm) = name.strip_prefix("dm/") {
                ("dm", dm)
            } else if name.contains('/') {
                ("channel", name)
            } else {
                ("server", name)
            };
            if !known.contains_key(&format!("{kind}:{local}")) {
                return invalid(format!(
                    "route `{}`: `{name}` is not in the world",
                    self.route
                ));
            }
            out.push_str(&hex(&id_of(kind, local)));
            rest = &rest[open + close + 1..];
        }
        out.push_str(rest);
        Ok(out)
    }

    /// Who runs a headless client while the world is seeded, and which channels the browser opens before the history is
    /// posted (a device added later cannot read what was sent before it joined).
    pub fn seed_plan(&self) -> SeedPlan {
        // The viewer first (its client reads the channel list), then everyone who posts, in order of first message.
        let mut clients = vec![self.viewer.clone()];
        let mut history: Vec<String> = Vec::new();
        for m in &self.world.messages {
            if !clients.contains(&m.sender) {
                clients.push(m.sender.clone());
            }
            // A poll's voters vote through the Bot from their own clients (the parity world's seed/polls.rs).
            for v in m.poll.iter().flat_map(|p| &p.votes) {
                if !clients.contains(&v.by) {
                    clients.push(v.by.clone());
                }
            }
            if !m.channel.starts_with("dm/") && !history.contains(&m.channel) {
                history.push(m.channel.clone());
            }
        }
        // The owner of a server with a Bot enables it (the parity world's seed/bot.rs), so it holds a client.
        for s in &self.world.servers {
            if s.bot.is_some() && !clients.contains(&s.owner) {
                clients.push(s.owner.clone());
            }
        }
        // The route's own text channels come last, with or without history: an empty channel is still opened.
        let mut route_channels = Vec::new();
        let mut rest = self.route.as_str();
        while let Some(open) = rest.find('{') {
            let Some(close) = rest[open..].find('}') else {
                break;
            };
            let name = &rest[open + 1..open + close];
            if name.contains('/')
                && !name.starts_with("dm/")
                && self
                    .world
                    .channel(name)
                    .is_some_and(|(_, c)| c.kind == ChannelKind::Text)
            {
                route_channels.push(name.to_owned());
            }
            rest = &rest[open + close + 1..];
        }
        let mut visit: Vec<String> = history
            .into_iter()
            .filter(|c| !route_channels.contains(c))
            .collect();
        visit.extend(route_channels);
        SeedPlan { clients, visit }
    }

    /// Checks every reference and rule of the file.
    pub fn validate(&self) -> Result<(), SpecError> {
        let (area, state) = match self.name.split_once('/') {
            Some((a, s)) if !a.is_empty() && !s.is_empty() && !s.contains('/') => (a, s),
            _ => return invalid(format!("name `{}` is not `<area>/<state>[-b]`", self.name)),
        };
        let slug = |s: &str| {
            s.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        };
        if !slug(area) || !slug(state) {
            return invalid(format!(
                "name `{}`: lower-case letters, digits and `-` only",
                self.name
            ));
        }
        let (w, h) = self.window;
        if !(320..=3840).contains(&w) || !(240..=2160).contains(&h) {
            return invalid(format!("window {w}x{h} is outside 320x240..3840x2160"));
        }
        self.world.validate()?;
        if !self.world.people.iter().any(|p| p.id == self.viewer) {
            return invalid(format!(
                "viewer `{}` is not a person of the world",
                self.viewer
            ));
        }
        if let Some(latest) = self.world.messages.iter().map(|m| m.ts).max()
            && self.clock < latest
        {
            return invalid(format!(
                "clock {} is before the latest message ({latest})",
                self.clock
            ));
        }
        if self.world.typing.iter().any(|t| t.person == self.viewer) {
            return invalid(format!(
                "typing: the viewer `{}` types for no one",
                self.viewer
            ));
        }
        self.resolved_route()?;
        for (n, step) in self.steps.iter().enumerate() {
            let empty = |s: &str| s.trim().is_empty();
            match step {
                Step::Click { web, gpui } | Step::Hover { web, gpui } => {
                    if empty(web) || empty(gpui) {
                        return invalid(format!("step {n}: `web` and `gpui` are both required"));
                    }
                }
                Step::Type { web, gpui, .. } => {
                    if empty(web) || empty(gpui) {
                        return invalid(format!("step {n}: `web` and `gpui` are both required"));
                    }
                }
                Step::Key { chord } => validate_chord(chord)
                    .map_err(|e| SpecError::Invalid(format!("step {n}: {e}")))?,
                Step::Attach { web, name, bytes } => {
                    if empty(web) || *bytes == 0 {
                        return invalid(format!(
                            "step {n}: `web` and a non-zero `bytes` are both required"
                        ));
                    }
                    if empty(name)
                        || name.contains(|c: char| c.is_whitespace() || c == '/' || c == '\\')
                    {
                        return invalid(format!(
                            "step {n}: `name` is one word with no path separator"
                        ));
                    }
                }
                Step::Settle | Step::Offline => {}
            }
        }
        Ok(())
    }
}

/// `kind:local=hex` joined by `;`, in key order.
pub fn ids_line(ids: &BTreeMap<String, [u8; 16]>) -> String {
    ids.iter()
        .map(|(k, v)| format!("{k}={}", hex(v)))
        .collect::<Vec<_>>()
        .join(";")
}

fn unique<'a>(what: &str, names: impl Iterator<Item = &'a str>) -> Result<(), SpecError> {
    let mut seen = BTreeSet::new();
    for name in names {
        if name.is_empty() || name.contains(['/', '{', '}', ';', '=', ':']) {
            return invalid(format!(
                "{what} id `{name}` is empty or has a reserved character"
            ));
        }
        if !seen.insert(name) {
            return invalid(format!("{what} id `{name}` is used twice"));
        }
    }
    Ok(())
}

impl WorldSpec {
    /// Every entity's stable id, by `kind:local`.
    pub fn ids(&self) -> BTreeMap<String, [u8; 16]> {
        let mut ids = BTreeMap::new();
        let mut put = |kind: &str, local: &str| {
            ids.insert(format!("{kind}:{local}"), derive_id(kind, local));
        };
        for p in &self.people {
            put("person", &p.id);
        }
        for s in &self.servers {
            put("server", &s.id);
            for c in &s.channels {
                put("channel", &format!("{}/{}", s.id, c.id));
            }
            for r in &s.roles {
                put("role", &format!("{}/{}", s.id, r.id));
            }
            for e in &s.emoji {
                put("emoji", &format!("{}/{}", s.id, e.name));
            }
        }
        for d in &self.dms {
            put("dm", &d.id);
        }
        for m in &self.messages {
            put("message", &m.key);
        }
        ids
    }

    /// The server and channel a `<server>/<channel>` path names.
    pub fn channel(&self, path: &str) -> Option<(&ServerSpec, &ChannelSpec)> {
        let (server, channel) = path.split_once('/')?;
        let server = self.servers.iter().find(|s| s.id == server)?;
        let channel = server.channels.iter().find(|c| c.id == channel)?;
        Some((server, channel))
    }

    fn person(&self, id: &str, what: &str) -> Result<(), SpecError> {
        if self.people.iter().any(|p| p.id == id) {
            Ok(())
        } else {
            invalid(format!("{what}: `{id}` is not a person of the world"))
        }
    }

    pub fn validate(&self) -> Result<(), SpecError> {
        unique("person", self.people.iter().map(|p| p.id.as_str()))?;
        unique("server", self.servers.iter().map(|s| s.id.as_str()))?;
        unique("dm", self.dms.iter().map(|d| d.id.as_str()))?;
        unique("message", self.messages.iter().map(|m| m.key.as_str()))?;
        for p in &self.people {
            if let Some(name) = &p.avatar {
                if !PICTURE_PATTERNS.contains(&name.as_str()) {
                    return invalid(format!(
                        "person {}: avatar pattern `{name}` is unknown",
                        p.id
                    ));
                }
                if p.bot {
                    return invalid(format!("person {}: a Bot shows no picture", p.id));
                }
            }
        }
        for s in &self.servers {
            if let Some(name) = &s.icon
                && !PICTURE_PATTERNS.contains(&name.as_str())
            {
                return invalid(format!("server {}: icon pattern `{name}` is unknown", s.id));
            }
            for e in &s.emoji {
                if !dilla_core::assets::emoji_name_ok(&e.name) {
                    return invalid(format!(
                        "server {}: `{}` is not an emoji name",
                        s.id, e.name
                    ));
                }
                if !PICTURE_PATTERNS.contains(&e.pattern.as_str()) {
                    return invalid(format!(
                        "server {}: emoji pattern `{}` is unknown",
                        s.id, e.pattern
                    ));
                }
            }
            unique(
                &format!("emoji of {}", s.id),
                s.emoji.iter().map(|e| e.name.as_str()),
            )?;
            unique(
                &format!("channel of {}", s.id),
                s.channels.iter().map(|c| c.id.as_str()),
            )?;
            unique(
                &format!("role of {}", s.id),
                s.roles.iter().map(|r| r.id.as_str()),
            )?;
            for m in &s.members {
                self.person(m, &format!("server {} members", s.id))?;
            }
            if !s.members.contains(&s.owner) {
                return invalid(format!(
                    "server {}: the owner `{}` is not a member",
                    s.id, s.owner
                ));
            }
            for c in &s.channels {
                if let Some(parent) = &c.parent {
                    let ok = s
                        .channels
                        .iter()
                        .any(|p| p.id == *parent && p.kind == ChannelKind::Category);
                    if !ok {
                        return invalid(format!(
                            "channel {}/{}: parent `{parent}` is not a category of the server",
                            s.id, c.id
                        ));
                    }
                    if c.kind == ChannelKind::Category {
                        return invalid(format!(
                            "channel {}/{}: a category has no parent",
                            s.id, c.id
                        ));
                    }
                }
            }
            for r in &s.roles {
                for m in &r.members {
                    if !s.members.contains(m) {
                        return invalid(format!(
                            "role {}/{}: `{m}` is not a member of the server",
                            s.id, r.id
                        ));
                    }
                }
            }
            if let Some(bot) = &s.bot {
                for name in &bot.capabilities {
                    if !BOT_CAPABILITIES.iter().any(|(n, _)| n == name) {
                        return invalid(format!(
                            "server {}: bot capability `{name}` is unknown",
                            s.id
                        ));
                    }
                }
                for id in &bot.bot_channels {
                    let text = s
                        .channels
                        .iter()
                        .any(|c| c.id == *id && c.kind == ChannelKind::Text);
                    if !text {
                        return invalid(format!(
                            "server {}: bot channel `{id}` is not a text channel of the server",
                            s.id
                        ));
                    }
                }
                if let Some(music) = &bot.music {
                    let voice = s
                        .channels
                        .iter()
                        .any(|c| c.id == music.channel && c.kind == ChannelKind::Voice);
                    if !voice {
                        return invalid(format!(
                            "server {}: music channel `{}` is not a voice channel of the server",
                            s.id, music.channel
                        ));
                    }
                    for track in music.track.iter().chain(&music.queue) {
                        let hex = track.id.len() == 32
                            && track
                                .id
                                .bytes()
                                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
                        let known = track
                            .requester
                            .as_ref()
                            .is_none_or(|r| s.members.contains(r));
                        if !hex || !known {
                            return invalid(format!(
                                "server {}: music track `{}` needs a 32-digit lower-case hex id and a member as requester",
                                s.id, track.title
                            ));
                        }
                    }
                }
            }
            if let Some(who) = s.away.iter().find(|a| !s.members.contains(a)) {
                return invalid(format!("server {}: away `{who}` must be a member", s.id));
            }
            // The message names the ban by its place only: who banned whom is moderation content.
            for (i, b) in s.bans.iter().enumerate() {
                if !s.members.contains(&b.user) || !s.members.contains(&b.by) || b.user == s.owner {
                    return invalid(format!(
                        "server {} ban {i}: both people must be members, and the owner cannot be banned",
                        s.id
                    ));
                }
            }
        }
        for d in &self.dms {
            if d.members.len() < 2 {
                return invalid(format!("dm {}: needs at least two people", d.id));
            }
            for m in &d.members {
                self.person(m, &format!("dm {} members", d.id))?;
            }
        }
        let mut seen: BTreeMap<&str, (&str, u64)> = BTreeMap::new();
        let mut last_ts: BTreeMap<&str, u64> = BTreeMap::new();
        for m in &self.messages {
            self.person(&m.sender, &format!("message {} sender", m.key))?;
            let members: Vec<&str> = if let Some(dm) = m.channel.strip_prefix("dm/") {
                let Some(dm) = self.dms.iter().find(|d| d.id == dm) else {
                    return invalid(format!("message {}: no dm `{}`", m.key, m.channel));
                };
                dm.members.iter().map(String::as_str).collect()
            } else {
                let Some((server, channel)) = self.channel(&m.channel) else {
                    return invalid(format!("message {}: no channel `{}`", m.key, m.channel));
                };
                if channel.kind != ChannelKind::Text {
                    return invalid(format!(
                        "message {}: `{}` is not a text channel",
                        m.key, m.channel
                    ));
                }
                server.members.iter().map(String::as_str).collect()
            };
            if !members.contains(&m.sender.as_str()) {
                return invalid(format!(
                    "message {}: `{}` is not in `{}`",
                    m.key, m.sender, m.channel
                ));
            }
            if m.previews.len() > 2 {
                return invalid(format!("message {}: at most two previews", m.key));
            }
            for p in &m.previews {
                if let Some(name) = &p.image
                    && !PICTURE_PATTERNS.contains(&name.as_str())
                {
                    return invalid(format!(
                        "message {}: preview image pattern `{name}` is unknown",
                        m.key
                    ));
                }
            }
            for (what, target) in [("reply_to", &m.reply_to), ("thread_of", &m.thread_of)] {
                if let Some(target) = target {
                    // Messages are oldest first: a reply names an earlier one of the same channel.
                    match seen.get(target.as_str()) {
                        Some((channel, _)) if *channel == m.channel => {}
                        _ => {
                            return invalid(format!(
                                "message {}: {what} `{target}` is not an earlier message of `{}`",
                                m.key, m.channel
                            ));
                        }
                    }
                }
            }
            if let Some(last) = last_ts.get(m.channel.as_str())
                && m.ts < *last
            {
                return invalid(format!(
                    "message {}: older than the message before it in `{}`",
                    m.key, m.channel
                ));
            }
            for r in &m.reactions {
                if r.emoji.is_empty() || r.by.is_empty() {
                    return invalid(format!(
                        "message {}: a reaction needs an emoji and a person",
                        m.key
                    ));
                }
                for by in &r.by {
                    self.person(by, &format!("message {} reaction", m.key))?;
                }
            }
            if let Some(poll) = &m.poll {
                if poll.options.len() < 2 {
                    return invalid(format!("message {}: a poll needs two options", m.key));
                }
                for v in &poll.votes {
                    if v.option >= poll.options.len() {
                        return invalid(format!("message {}: vote for option {}", m.key, v.option));
                    }
                    self.person(&v.by, &format!("message {} vote", m.key))?;
                }
            }
            seen.insert(&m.key, (&m.channel, m.ts));
            last_ts.insert(&m.channel, m.ts);
        }
        for call in &self.calls {
            let ok = call.channel.strip_prefix("dm/").map_or_else(
                || {
                    self.channel(&call.channel)
                        .is_some_and(|(_, c)| c.kind == ChannelKind::Voice)
                },
                |dm| self.dms.iter().any(|d| d.id == dm),
            );
            if !ok {
                return invalid(format!(
                    "call `{}` is not a voice channel or dm",
                    call.channel
                ));
            }
            for p in &call.participants {
                self.person(&p.person, "call participant")?;
            }
            for l in &call.chat {
                self.person(&l.person, "call chat line")?;
            }
        }
        for p in &self.blocked {
            self.person(p, "blocked person")?;
        }
        // A read marker names a message of its channel (a thread's, a reply of it).
        for r in &self.read {
            let find = |key: &str| self.messages.iter().find(|m| m.key == key);
            let ok = find(&r.after).is_some_and(|m| {
                m.channel == r.channel
                    && match &r.thread {
                        Some(root) => {
                            m.thread_of.as_deref() == Some(root.as_str())
                                && find(root).is_some_and(|root| root.channel == r.channel)
                        }
                        None => m.thread_of.is_none(),
                    }
            });
            if !ok {
                return invalid(format!(
                    "read marker after `{}`: not a message of `{}`{}",
                    r.after,
                    r.channel,
                    if r.thread.is_some() { "'s thread" } else { "" }
                ));
            }
        }
        for t in &self.typing {
            self.person(&t.person, "typing")?;
            let members: Vec<&str> = if let Some(dm) = t.channel.strip_prefix("dm/") {
                let Some(dm) = self.dms.iter().find(|d| d.id == dm) else {
                    return invalid(format!("typing: no dm `{}`", t.channel));
                };
                dm.members.iter().map(String::as_str).collect()
            } else {
                let Some((server, channel)) = self.channel(&t.channel) else {
                    return invalid(format!("typing: no channel `{}`", t.channel));
                };
                if channel.kind != ChannelKind::Text {
                    return invalid(format!("typing: `{}` is not a text channel", t.channel));
                }
                server.members.iter().map(String::as_str).collect()
            };
            if !members.contains(&t.person.as_str()) {
                return invalid(format!("typing: `{}` is not in `{}`", t.person, t.channel));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = r#"{
      "name": "shell/minimal", "window": [1280, 800], "viewer": "ada", "clock": 1000,
      "route": "/c/{midgard}/{midgard/general}",
      "world": {
        "people": [{"id": "ada", "display": "Ada"}, {"id": "mira", "display": "Mira"}],
        "servers": [{"id": "midgard", "name": "Midgard", "owner": "ada", "members": ["ada", "mira"],
          "channels": [{"id": "general", "kind": "text", "name": "general"}]}],
        "messages": [{"key": "m1", "channel": "midgard/general", "sender": "mira", "ts": 990, "body": "hi"}]
      },
      "steps": [{"do": "key", "chord": "ctrl-k"}, {"do": "settle"}]
    }"#;

    fn fixture() -> ScreenFixture {
        ScreenFixture::parse(MINIMAL).unwrap()
    }

    #[test]
    fn minimal_fixture_parses_and_resolves_its_route() {
        let f = fixture();
        let route = f.resolved_route().unwrap();
        assert!(route.starts_with("/c/"), "{route}");
        assert_eq!(route.len(), "/c/".len() + 32 + 1 + 32);
        assert_eq!(f.steps.len(), 2);
    }

    /// Task 22b: a fixture may hold a settings read open or refuse the Voice section's writes; the field round-trips,
    /// is absent from a fixture that sets neither, and refuses what it does not know.
    #[test]
    fn the_settings_state_round_trips() {
        let with = |settings: &str| {
            MINIMAL.replacen(
                r#""steps":"#,
                &format!(r#""settings": {settings}, "steps":"#),
                1,
            )
        };
        let f = ScreenFixture::parse(&with(
            r#"{"loading": ["devices"], "refuseVoiceWrites": true}"#,
        ))
        .unwrap();
        let s = f.settings.clone().expect("a settings state");
        assert_eq!(s.loading, [SettingsRead::Devices]);
        assert!(s.refuse_voice_writes);
        let back: ScreenFixture =
            serde_json::from_str(&serde_json::to_string(&f).unwrap()).unwrap();
        assert_eq!(back, f, "round-trips");
        assert_eq!(fixture().settings, None);
        assert!(
            !serde_json::to_string(&fixture())
                .unwrap()
                .contains("settings"),
            "absent when unset"
        );
        assert!(ScreenFixture::parse(&with(r#"{"loading": ["profile"]}"#)).is_err());
        assert!(ScreenFixture::parse(&with(r#"{"refuse": true}"#)).is_err());
    }

    /// A person's presence and how far the read of the people came round-trip, are absent when unset, and refuse a word they
    /// do not know.
    #[test]
    fn a_person_s_presence_and_the_members_read_round_trip() {
        let person = |presence: &str| {
            MINIMAL.replacen(
                r#""display": "Mira""#,
                &format!(r#""display": "Mira", "presence": "{presence}""#),
                1,
            )
        };
        let read = |read: &str| {
            MINIMAL.replacen(
                r#""steps":"#,
                &format!(r#""members_read": "{read}", "steps":"#),
                1,
            )
        };
        let dnd = ScreenFixture::parse(&person("dnd")).unwrap();
        assert_eq!(dnd.world.people[1].presence, Some(PresenceSpec::Dnd));
        let failed = ScreenFixture::parse(&read("failed")).unwrap();
        assert_eq!(failed.members_read, Some(MembersRead::Failed));
        for f in [dnd, failed] {
            let back: ScreenFixture =
                serde_json::from_str(&serde_json::to_string(&f).unwrap()).unwrap();
            assert_eq!(back, f);
        }
        let plain = serde_json::to_string(&fixture()).unwrap();
        assert!(!plain.contains("presence") && !plain.contains("members_read"));
        assert!(ScreenFixture::parse(&person("away")).is_err());
        assert!(ScreenFixture::parse(&read("slow")).is_err());
    }

    /// Decision D9: a server may carry a Bot, whose capabilities are known names and whose Bot channels are text channels
    /// of the server; anything else is refused with the usual error text.
    #[test]
    fn a_bot_extension_parses_and_validates() {
        let with = |bot: &str| {
            MINIMAL.replacen(
                r#""members": ["ada", "mira"],"#,
                &format!(r#""members": ["ada", "mira"], "bot": {bot},"#),
                1,
            )
        };
        let f = ScreenFixture::parse(&with(
            r#"{"capabilities": ["welcome", "polls"], "botChannels": ["general"]}"#,
        ))
        .unwrap();
        let bot = f.world.servers[0].bot.as_ref().expect("a bot");
        assert_eq!(bot.capability_bits(), (1 << 1) | (1 << 8));
        assert_eq!(bot.bot_channels, ["general"]);
        assert_eq!(fixture().world.servers[0].bot, None);
        let refused = |bot: &str| ScreenFixture::parse(&with(bot)).unwrap_err().to_string();
        assert!(
            refused(r#"{"capabilities": ["welcom"], "botChannels": []}"#)
                .contains("capability `welcom` is unknown")
        );
        assert!(
            refused(r#"{"capabilities": [], "botChannels": ["lounge"]}"#)
                .contains("bot channel `lounge` is not a text channel")
        );
        assert!(
            ScreenFixture::parse(&with(
                r#"{"capabilities": [], "botChannels": [], "extra": 1}"#
            ))
            .is_err()
        );
    }

    /// Task 35: a Bot's player belongs to a voice channel of the server, and its tracks carry hex ids and member requesters.
    #[test]
    fn a_bot_music_player_names_a_voice_channel_and_hex_tracks() {
        let with = |music: &str| {
            MINIMAL
                .replacen(
                    r#""members": ["ada", "mira"],"#,
                    &format!(
                        r#""members": ["ada", "mira"], "bot": {{"capabilities": ["music"], "botChannels": [], "music": {music}}},"#
                    ),
                    1,
                )
                .replacen(
                    r#""name": "general"}]"#,
                    r#""name": "general"}, {"id": "lounge", "kind": "voice", "name": "Lounge"}]"#,
                    1,
                )
        };
        let track = |id: &str, by: &str| {
            format!(
                r#"{{"id": "{id}", "title": "T", "artist": "A", "durationMs": 1000, "requester": "{by}"}}"#
            )
        };
        let hex = "0a".repeat(16);
        let ok = ScreenFixture::parse(&with(&format!(
            r#"{{"channel": "lounge", "track": {}, "volume": 50}}"#,
            track(&hex, "ada")
        )));
        assert!(ok.is_ok(), "{ok:?}");
        let refused = |music: String| ScreenFixture::parse(&with(&music)).unwrap_err().to_string();
        assert!(
            refused(r#"{"channel": "general", "volume": 50}"#.into())
                .contains("music channel `general` is not a voice channel")
        );
        assert!(
            refused(format!(
                r#"{{"channel": "lounge", "track": {}, "volume": 50}}"#,
                track("xyz", "ada")
            ))
            .contains("music track `T`")
        );
        assert!(
            refused(format!(
                r#"{{"channel": "lounge", "track": {}, "volume": 50}}"#,
                track(&hex, "nobody")
            ))
            .contains("music track `T`")
        );
    }

    /// Task 19b: a fixture names its density, regular when it names none, and an unknown one is refused.
    #[test]
    fn a_fixture_names_its_density() {
        assert_eq!(fixture().density, FixtureDensity::Regular);
        let named = |d: &str| MINIMAL.replacen('{', &format!("{{\"density\": \"{d}\","), 1);
        let parse = |d: &str| ScreenFixture::parse(&named(d)).map(|f| f.density);
        assert_eq!(parse("compact"), Ok(FixtureDensity::Compact));
        assert_eq!(parse("cozy"), Ok(FixtureDensity::Cozy));
        assert!(parse("tight").is_err());
    }

    #[test]
    fn an_emoji_placeholder_becomes_its_derived_id() {
        let id = hex(&derive_id("emoji", "midgard/party"));
        assert_eq!(
            expand_emoji("a <:party:{emoji:midgard/party}> b"),
            format!("a <:party:{id}> b")
        );
        assert_eq!(expand_emoji("no {emoji:open"), "no {emoji:open");
        assert_eq!(expand_emoji("{other} text"), "{other} text");
    }

    #[test]
    fn ids_are_stable_and_distinct() {
        let ids = fixture().ids();
        assert_eq!(ids["person:ada"], derive_id("person", "ada"));
        // The bytes themselves: `printf 'dilla-parity/1\0person\0ada' | sha256sum | cut -c1-32`. Goldens are ordered by ids.
        assert_eq!(hex(&ids["person:ada"]), "4e2e9b704386864f3393c8ac5c14b264");
        assert_ne!(ids["person:ada"], ids["person:mira"]);
        // The same local name of another kind is another id.
        assert_ne!(derive_id("person", "x"), derive_id("server", "x"));
    }

    #[test]
    fn digest_is_sha256() {
        assert_eq!(
            digest(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn unknown_fields_are_refused() {
        let bad = MINIMAL.replace("\"clock\": 1000,", "\"clock\": 1000, \"colour\": 1,");
        assert!(matches!(
            ScreenFixture::parse(&bad),
            Err(SpecError::Json(_))
        ));
    }

    fn refused(edit: impl Fn(&str) -> String) -> String {
        match ScreenFixture::parse(&edit(MINIMAL)) {
            Err(SpecError::Invalid(why)) => why,
            other => panic!("expected an invalid fixture, got {other:?}"),
        }
    }

    /// A ban is moderation content: neither its Debug output (nor a whole fixture's) nor the refusal of a bad one names who
    /// banned whom, or why.
    #[test]
    fn a_ban_never_names_its_people_or_reason_in_debug_or_refusals() {
        let banned = |user: &str| {
            MINIMAL.replace(
                "\"channels\": [{\"id\": \"general\", \"kind\": \"text\", \"name\": \"general\"}]}]",
                &format!(
                    "\"channels\": [{{\"id\": \"general\", \"kind\": \"text\", \"name\": \"general\"}}], \
                     \"bans\": [{{\"user\": \"{user}\", \"by\": \"ada\", \"reason\": \"secret-reason\", \"hours\": 24}}]}}]"
                ),
            )
        };
        let f = ScreenFixture::parse(&banned("mira")).unwrap();
        let ban = &f.world.servers[0].bans[0];
        assert_eq!((ban.user.as_str(), ban.by.as_str()), ("mira", "ada"));
        for shown in [format!("{ban:?}"), format!("{:?}", f.world.servers[0])] {
            let bans = &shown[shown.find("BanSpec").expect("the ban is listed")..];
            assert!(
                !bans.contains("mira") && !bans.contains("ada") && !bans.contains("secret-reason"),
                "the ban's Debug names no one and no reason"
            );
        }
        // The owner cannot be banned; the refusal names neither the person nor the banner.
        let why = refused(|_| banned("ada"));
        assert!(why.contains("ban 0"), "{why}");
        assert!(
            !why.contains("ada") && !why.contains("secret-reason"),
            "{why}"
        );
    }

    #[test]
    fn dangling_references_are_refused() {
        assert!(
            refused(|s| s.replace("\"sender\": \"mira\"", "\"sender\": \"zed\"")).contains("zed")
        );
        assert!(
            refused(|s| s.replace("\"viewer\": \"ada\"", "\"viewer\": \"zed\"")).contains("viewer")
        );
        assert!(
            refused(|s| s.replace("midgard/general\", \"sender", "midgard/nope\", \"sender"))
                .contains("no channel")
        );
        assert!(refused(|s| s.replace("{midgard/general}", "{midgard/nope}")).contains("route"));
        assert!(refused(|s| s.replace("\"clock\": 1000", "\"clock\": 5")).contains("clock"));
        assert!(refused(|s| s.replace("shell/minimal", "minimal")).contains("name"));
    }

    #[test]
    fn replies_name_an_earlier_message_of_the_same_channel() {
        let with_reply = |target: &str| {
            MINIMAL.replace(
                "\"body\": \"hi\"}",
                &format!(
                    "\"body\": \"hi\"}}, {{\"key\": \"m2\", \"channel\": \"midgard/general\", \"sender\": \"ada\", \"ts\": 995, \"body\": \"yo\", \"reply_to\": \"{target}\"}}"
                ),
            )
        };
        ScreenFixture::parse(&with_reply("m1")).unwrap();
        assert!(matches!(
            ScreenFixture::parse(&with_reply("m9")),
            Err(SpecError::Invalid(_))
        ));
    }

    #[test]
    fn chords_follow_the_grammar() {
        for ok in [
            "enter",
            "tab",
            "shift-tab",
            "escape",
            "up",
            "ctrl-k",
            "ctrl-shift-m",
            "f5",
            "a",
        ] {
            validate_chord(ok).unwrap();
        }
        for bad in [
            "",
            "ctrl-",
            "ctrl-ctrl2",
            "meta-k",
            "Enter",
            "ctrl-kk",
            "f13",
            "super-k",
        ] {
            assert!(validate_chord(bad).is_err(), "{bad} should be refused");
        }
    }

    /// Task 34: who is typing where parses; an unknown person or channel, a channel the person is not in, a voice channel and
    /// the viewer are refused with the usual error text.
    #[test]
    fn typing_parses_and_validates() {
        let with = |typing: &str| {
            MINIMAL.replacen(
                r#""messages": ["#,
                &format!(r#""typing": {typing}, "messages": ["#),
                1,
            )
        };
        let f = ScreenFixture::parse(&with(
            r#"[{"person": "mira", "channel": "midgard/general"}]"#,
        ))
        .unwrap();
        assert_eq!(f.world.typing.len(), 1);
        assert_eq!(f.world.typing[0].person, "mira");
        for (bad, why) in [
            (
                r#"[{"person": "zed", "channel": "midgard/general"}]"#,
                "typing: `zed` is not a person of the world",
            ),
            (
                r#"[{"person": "mira", "channel": "midgard/nope"}]"#,
                "typing: no channel `midgard/nope`",
            ),
            (
                r#"[{"person": "mira", "channel": "dm/none"}]"#,
                "typing: no dm `dm/none`",
            ),
            (
                r#"[{"person": "ada", "channel": "midgard/general"}]"#,
                "typing: the viewer `ada` types for no one",
            ),
        ] {
            let err = ScreenFixture::parse(&with(bad)).unwrap_err().to_string();
            assert_eq!(err, why, "{bad}");
        }
        // A voice channel has no typing, and a person who is not in the server cannot type in it.
        let voice = MINIMAL.replace(
            r#"{"id": "general", "kind": "text", "name": "general"}]"#,
            r#"{"id": "general", "kind": "text", "name": "general"}, {"id": "lounge", "kind": "voice", "name": "lounge"}]"#,
        );
        let voice = voice.replacen(
            r#""messages": ["#,
            r#""typing": [{"person": "mira", "channel": "midgard/lounge"}], "messages": ["#,
            1,
        );
        assert_eq!(
            ScreenFixture::parse(&voice).unwrap_err().to_string(),
            "typing: `midgard/lounge` is not a text channel"
        );
        let outsider = MINIMAL
            .replace(
                r#"{"id": "mira", "display": "Mira"}]"#,
                r#"{"id": "mira", "display": "Mira"}, {"id": "bjorn", "display": "Bjorn"}]"#,
            )
            .replacen(
                r#""messages": ["#,
                r#""typing": [{"person": "bjorn", "channel": "midgard/general"}], "messages": ["#,
                1,
            );
        assert_eq!(
            ScreenFixture::parse(&outsider).unwrap_err().to_string(),
            "typing: `bjorn` is not in `midgard/general`"
        );
    }

    /// Task 42: the `attach` step parses and is validated (a name of one word, a size).
    #[test]
    fn the_attach_step_parses_and_is_validated() {
        let with = |step: &str| {
            MINIMAL.replace(
                r#""steps": [{"do": "key", "chord": "ctrl-k"}, {"do": "settle"}]"#,
                &format!(r#""steps": [{step}]"#),
            )
        };
        let ok = ScreenFixture::parse(&with(
            r#"{"do": "attach", "web": "css=input[type=file]", "name": "big.bin", "bytes": 26214401}"#,
        ))
        .unwrap();
        assert_eq!(
            ok.steps,
            [Step::Attach {
                web: "css=input[type=file]".into(),
                name: "big.bin".into(),
                bytes: 26_214_401
            }]
        );
        for bad in [
            r#"{"do": "attach", "web": "css=input", "name": "a b", "bytes": 5}"#,
            r#"{"do": "attach", "web": "css=input", "name": "../x", "bytes": 5}"#,
            r#"{"do": "attach", "web": "css=input", "name": "x", "bytes": 0}"#,
            r#"{"do": "attach", "web": " ", "name": "x", "bytes": 5}"#,
        ] {
            assert!(ScreenFixture::parse(&with(bad)).is_err(), "{bad}");
        }
    }

    /// Task 34: the `offline` step parses with no fields.
    #[test]
    fn the_offline_step_parses() {
        let with = MINIMAL.replace(
            r#""steps": [{"do": "key", "chord": "ctrl-k"}, {"do": "settle"}]"#,
            r#""steps": [{"do": "offline"}, {"do": "settle"}]"#,
        );
        let f = ScreenFixture::parse(&with).unwrap();
        assert_eq!(f.steps, [Step::Offline, Step::Settle]);
    }

    #[test]
    fn a_shot_replaces_derived_ids_and_is_checked() {
        let f = fixture();
        let real = "00112233445566778899aabbccddeeff";
        let shot = |key: &str, value: &str| Shot {
            digest: String::new(),
            shift: 0,
            hand_migrated: false,
            ids: [(key.to_owned(), value.to_owned())].into(),
        };
        let ids = f.effective_ids(Some(&shot("person:ada", real))).unwrap();
        assert_eq!(hex(&ids["person:ada"]), real);
        assert_eq!(ids["person:mira"], derive_id("person", "mira"));
        for bad in [
            shot("person:ada", "+0112233445566778899aabbccddeef"),
            shot("person:ada", "xyz"),
            shot("person:ada", &real.to_uppercase()),
            shot("person:zed", real),
        ] {
            assert!(f.effective_ids(Some(&bad)).is_err(), "{bad:?}");
        }
        assert!(f.fixture_line_with("d", &ids).contains(real));
    }

    #[test]
    fn an_empty_world_still_has_a_viewer_client_and_opens_the_routes_channel() {
        let empty = MINIMAL.replace(
            r#""messages": [{"key": "m1", "channel": "midgard/general", "sender": "mira", "ts": 990, "body": "hi"}]"#,
            r#""messages": []"#,
        );
        let plan = ScreenFixture::parse(&empty).unwrap().seed_plan();
        assert_eq!(plan.clients, ["ada"]);
        assert_eq!(plan.visit, ["midgard/general"]);
        // With history: posters join the viewer, and the route's channel is visited last.
        let plan = fixture().seed_plan();
        assert_eq!(plan.clients, ["ada", "mira"]);
        assert_eq!(plan.visit, ["midgard/general"]);
    }

    #[test]
    fn phase_defaults_to_ready() {
        assert_eq!(fixture().phase, Phase::Ready);
        let out = MINIMAL.replace(
            "\"clock\": 1000,",
            "\"clock\": 1000, \"phase\": \"signed_out\",",
        );
        assert_eq!(ScreenFixture::parse(&out).unwrap().phase, Phase::SignedOut);
    }

    #[test]
    fn fixture_line_carries_name_digest_and_ids() {
        let f = fixture();
        let line = f.fixture_line(&digest(MINIMAL.as_bytes()));
        assert!(line.starts_with("fixture shell/minimal "));
        assert!(line.contains("person:ada="));
        assert!(line.contains("channel:midgard/general="));
    }
}
