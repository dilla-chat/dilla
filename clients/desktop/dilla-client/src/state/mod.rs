//! What the UI observes: one immutable [`AppState`] snapshot, replaced whole on every change and published through a
//! `tokio::sync::watch` channel ([`crate::client::Client::state`]). The slices mirror the TS worker's state slices
//! (`packages/client-core/src/state/types.ts`) by name: `connection`, `account`, `communities`, `channels:<id>`
//! (here one list with the community on each channel), `members:<id>`, `timeline:<id>` and `badges` (here `unread`).
//! Nothing here holds key material: message bodies are plaintext the core already decrypted and stored.

use std::collections::{BTreeSet, HashMap};
use std::fmt;

pub mod account;
pub mod attachments;
pub mod avatars;
pub mod bot;
pub mod bot_admin;
pub mod channels;
pub mod diagnostics;
pub mod dms;
pub mod emoji;
pub mod factors;
pub mod members;
pub mod messages;
pub mod onboarding;
pub mod profile;
pub mod removed;
pub mod restore;
pub mod ring;
pub mod roles;
pub mod search;
pub mod server_admin;
pub mod soundboard;
pub mod threads;
pub mod trust;
pub mod unread;
pub mod voice;
pub mod voice_prefs;

pub use channels::{Channel, ChannelGroupState, Community};
pub use members::Member;
pub use messages::{
    PendingAction, Provenance, TIMELINE_PAGE, Timeline, TimelineItem, TimelineItemState,
};
pub use unread::{BadgeState, DividerKey, MentionRow, MentionsInbox, mention_total};

macro_rules! id16 {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {$(
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub [u8; 16]);

        impl $name {
            /// 32 lower-case hex digits, the form every route and slice key uses.
            pub fn hex(&self) -> String {
                hex(&self.0)
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({})", stringify!($name), self.hex())
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.hex())
            }
        }
    )*};
}

id16!(
    /// A channel (`ChannelSummary.id`).
    ChannelId,
    /// A community (a "server" in the UI).
    CommunityId,
    /// An MLS group (a channel's text group).
    GroupId,
    /// An account.
    UserId,
    /// A device of an account.
    DeviceId,
    /// A message's id (an outbox row's, kept when it is stored).
    MessageId,
);

/// A decrypted text (a message body, an excerpt, a draft, a sealed Bot argument) in Debug output: its length only, so
/// end-to-end-encrypted content never reaches a log, a panic message or test output through `{:?}`.
pub struct Redacted<'a>(pub &'a str);

impl fmt::Debug for Redacted<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<{} bytes>", self.0.len())
    }
}

/// [`Redacted`] for a list of texts: their count and total length.
pub struct RedactedList<'a>(pub &'a [String]);

impl fmt::Debug for RedactedList<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bytes: usize = self.0.iter().map(String::len).sum();
        write!(f, "<{} texts, {bytes} bytes>", self.0.len())
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// `ConnectionState.status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ConnectionStatus {
    #[default]
    Offline,
    Connecting,
    Online,
}

/// `ConnectionState`: the gateway as the UI shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConnectionState {
    pub status: ConnectionStatus,
    /// The instance generation of the newest ready.
    pub generation: Option<u64>,
    /// The wire version the ready connection selected.
    pub wire_version: Option<u64>,
    /// How many readies this client has had (each reconnect, each renewed session adds one).
    pub readies: u64,
}

/// `AccountState.phase`, narrowed to what a running client reaches (sign-up and sign-in are the UI's flows).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AccountPhase {
    /// Opening the store and establishing the session.
    #[default]
    Loading,
    /// Signed in and syncing.
    Ready,
    /// The account owes a second factor (gateway close 4003 "second factor required", or a refusal
    /// E_FACTOR_REQUIRED): the session stands, the UI asks for the factor, then the client starts again.
    FactorSetup,
    /// The device was revoked: a refused session (close 4004 or 4003, an upgrade 401) could not be established again
    /// from the device key (the instance no longer answers its challenge). Sign in again.
    Revoked,
    /// The instance refused this client's version (close 4006): `upgrade` when this client must update; `instance` when
    /// the instance is the older side (controller.ts `reason: 'instance'`).
    VersionRefused { upgrade: bool, instance: bool },
    /// The client stopped for good and nothing on this device was changed: [`AccountState::failure`] says why. Restart the
    /// client (the store reopens from disk, and the instance is held to its pin again).
    Failed,
}

/// Why the account is [`AccountPhase::Failed`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountFailure {
    /// The local store's core or a job panicked, so what it holds may be inconsistent, or the store has no identity any
    /// more to sign in with.
    Broken,
    /// The instance's signer key is not the one this device pinned, or another instance answers.
    OtherHost,
    /// The server was restored from a backup and does not know this device. Nobody removed the device, and this store can
    /// hold the only copy of what came after the backup.
    ServerRestored,
}

impl AccountFailure {
    /// The code the screen names: for a changed or a restored host the one its next start reports.
    pub fn code(self) -> &'static str {
        match self {
            Self::Broken => "E_CORE_STORAGE",
            Self::OtherHost => "E_CORE_STATE",
            Self::ServerRestored => "E_SERVER_RESTORED",
        }
    }
}

/// `AccountState`, the part a running client knows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccountState {
    pub phase: AccountPhase,
    pub user_id: Option<UserId>,
    pub device_id: Option<DeviceId>,
    pub username: String,
    /// The account record's sync on this device ([`account::SyncState`]).
    pub sync: account::SyncState,
    /// Why the phase is [`AccountPhase::Failed`]; `None` in every other phase.
    pub failure: Option<AccountFailure>,
}

/// The whole observable state. Every value is immutable; the client replaces the snapshot on each change.
#[derive(Clone, Debug, Default)]
pub struct AppState {
    pub account: AccountState,
    pub connection: ConnectionState,
    pub communities: Vec<Community>,
    /// The community list has been read at least once (Shell.tsx `communities !== undefined`): until then an empty
    /// `communities` is "not read yet", not "in no server".
    pub communities_loaded: bool,
    /// Every channel of every community, by community then position.
    pub channels: Vec<Channel>,
    /// `timeline:<channel>`: the channels whose text group this device holds.
    pub timelines: HashMap<ChannelId, Timeline>,
    /// `members:<community>`.
    pub members: HashMap<CommunityId, Vec<Member>>,
    /// `badges`: unread and mention counts per channel; a channel without unread rows is absent.
    pub unread: HashMap<ChannelId, BadgeState>,

    // The Wave 1 areas' slices (Task 1's scaffold, clients/desktop/OWNERSHIP.md): each is one task's type in that task's
    // file, published through the client's publisher; each task adds fields to its own type, never a field here.
    /// Task 9: typing, pins, slow mode.
    pub messages: messages::MessagesState,
    /// Task 11.
    pub threads: threads::ThreadState,
    /// Task 12 (attachments and GIFs).
    pub attachments: attachments::AttachmentState,
    /// Task 13.
    pub dms: dms::DmState,
    /// Task 13.
    pub trust: trust::TrustState,
    /// Task 14: presence and the members area's extras (the member lists stay in `members`).
    pub people: members::PeopleState,
    /// Task 14.
    pub roles: roles::RoleState,
    /// Task 15.
    pub server_admin: server_admin::ServerAdminState,
    /// Task 16 (profile and devices).
    pub profile: profile::ProfileState,
    /// Task 17.
    pub voice: voice::VoiceState,
    /// Task 18 (rings, blocked calls, AFK).
    pub ring: ring::RingState,
    /// Task 19.
    pub voice_prefs: voice_prefs::VoicePrefsState,
    /// The soundboard plan's slice (Task 8): the catalogs, who is playing, the press notice and the volume.
    pub soundboard: soundboard::SoundboardState,
    /// Wire 9: profile pictures and server icons (`features::avatars`).
    pub avatars: avatars::AvatarState,
    /// Wire 10: custom server emoji, the default skin tone and the recent emoji (`features::emoji`).
    pub emoji: emoji::EmojiState,
    /// Task 20 (commands, private results, polls, reminders).
    pub bot: bot::BotState,
    /// Task 21 (Bot admin and music).
    pub bot_admin: bot_admin::BotAdminState,
    /// Task 22: mutes and notification defaults (the counts stay in `unread`).
    pub notify: unread::NotifyState,
    /// The read marker of each open view as it stood when the view opened (the "new messages" divider's place): a channel's
    /// top level or one thread.
    pub dividers: HashMap<DividerKey, u64>,
    /// The mentions inbox ([`crate::features::mentions::Mentions`]).
    pub mentions: MentionsInbox,
    /// Task 23.
    pub search: search::SearchState,
    /// Task 24.
    pub diagnostics: diagnostics::DiagnosticsState,
    /// Task 25.
    pub onboarding: onboarding::OnboardingState,
    /// Task 26.
    pub factors: factors::FactorState,
    /// Task 15: the servers the community list dropped without this account leaving them, newest last (at most
    /// [`removed::REMOVALS_MAX`]); the shell shows each as a dismissible banner.
    pub removal_notices: Vec<removed::RemovalNotice>,
    /// Task 32 (Create.tsx `rememberMade`): the channels this client made in this session, a new server's starters
    /// among them. An empty one says "nothing here yet" instead of "older messages are not shown".
    pub made_channels: BTreeSet<ChannelId>,
    /// The people this account blocked on this device ([`crate::features::blocks`]): read from the core's local store at
    /// sign-in and after each change. Never sent to the instance.
    pub blocked: BTreeSet<UserId>,
    /// The block list could not be read at start ([`crate::features::blocks::initial_blocked`]): `blocked` is empty
    /// because nothing is known, not because nobody is blocked. Cleared by the next read that succeeds.
    pub blocked_unreadable: bool,
    /// Part C wave 3: the restore of the account's history archive on this device ([`restore::RestoreState`]).
    pub restore: restore::RestoreState,
    /// Part C wave 3: the account's archive storage as the instance last reported it (`None`: not known yet).
    pub archive_usage: Option<restore::ArchiveUsage>,
    /// Part C wave 4: the import of history shared with this device, per channel ([`messages::SharedImport`]).
    pub shared_imports: HashMap<ChannelId, messages::SharedImport>,
}

impl AppState {
    pub fn channel(&self, id: ChannelId) -> Option<&Channel> {
        self.channels.iter().find(|c| c.id == id)
    }

    /// What the log of `channel` shows, oldest first: its timeline, then the messages that are still on their way to the
    /// outbox.
    pub fn log_items(&self, channel: ChannelId) -> impl Iterator<Item = &TimelineItem> {
        let stored = self.timelines.get(&channel).into_iter();
        let sending = self.messages.sending.iter();
        let sending = sending.filter(move |s| s.channel == channel);
        stored
            .flat_map(|t| &t.items)
            .chain(sending.map(|s| &s.item))
    }

    /// The channel named `name` in community `community`.
    pub fn channel_named(&self, community: CommunityId, name: &str) -> Option<&Channel> {
        self.channels
            .iter()
            .find(|c| c.community_id == community && c.name == name)
    }

    /// The unread count of `channel` (0 when it has no badge).
    pub fn unread_of(&self, channel: ChannelId) -> u32 {
        self.unread.get(&channel).map_or(0, |b| b.unread)
    }
}
