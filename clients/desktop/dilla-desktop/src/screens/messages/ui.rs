//! What the messages area keeps between frames: the open editors, the delete asked about, the open "more" menu, the
//! pins dialog and the row a jump flashes. The timeline is a function of the client's state, so this lives in one
//! entity of the window ([`ui`]); a message action (a closure the toolbar calls) reaches it through [`handle`].

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{BuildHasher as _, Hash as _, Hasher as _, RandomState};
use std::rc::{Rc, Weak};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use dilla_client::Client;
use dilla_client::features::moderation::{
    Evidence, REMOVAL_REASON_MAX_BYTES, Refusal, Removal, RemovalOutcome, removal_reason_ok,
};
use dilla_client::features::sending;
use dilla_client::state::messages::{KeptFiles, ReasonEnd};
use dilla_client::state::{
    AppState, ChannelId, CommunityId, Member, MessageId, TimelineItem, TimelineItemState, UserId,
};
use gpui::{
    App, AppContext as _, Context, Entity, EntityId, EntityInputHandler as _, FocusHandle,
    Focusable as _, Subscription, Task, Window,
};
use gpui_component::input::{InputEvent, TextareaState};
use zeroize::Zeroizing;

use super::anew::{self, Edited, Now};
use super::log_said::LogSaid;
use super::markdown::Body;
use super::mentions::{
    MentionMember, MentionRole, channel_links, edit_roles, editable_text_with_emoji,
    encode_channels, encode_mentions, mention_roles,
};
use super::selection::{Geometry, LogSelection};
use crate::slots::SlotCx;
use crate::strings::{t, tf};

/// The message editor's budget (MessageEditor `maxLength`).
pub const EDIT_MAX: usize = 4000;
/// How long a jump's flash lasts (`--duration-flash`).
pub const FLASH: Duration = Duration::from_millis(1400);

/// A message being edited. Its editor is open, with its own text, until it is saved or cancelled.
pub struct Editing {
    pub key: String,
    pub channel: ChannelId,
    pub msg: MessageId,
    /// Set from the item when the editor opened; only the viewer's own message, from any of their devices, gets one.
    pub mine: bool,
    pub input: Entity<TextareaState>,
    /// The text the editor opened with.
    opened: String,
    /// The message was deleted: there is nothing to save to.
    gone: bool,
    /// `None` while a fixture is drawn: saving then only closes the editor.
    client: Option<Rc<Client>>,
    /// The window the editor opened in: a refused save is said there.
    window: gpui::WindowId,
    members: Vec<MentionMember>,
    /// The members' usernames, which a role's name may not shadow (`mention_roles`).
    usernames: Vec<String>,
    /// The message's text as the editor opened it: a role it already names stays encodable (`editRoles`).
    body: String,
    roles: Vec<MentionRole>,
    broadcast: bool,
    /// The message's custom emoji, shown as `:name:` and bound where they stand, so a save sends each back as its token
    /// and a `:name:` typed in the edit stays text (the composer's rule).
    picks: super::shortcodes::EmojiPicks,
    _subscription: Subscription,
}

/// What a refused edit says (`None` when it was queued): the changed-key copy for the trust gate's refusal, else
/// `shell.banner.commandError` with the refusal's code.
pub(crate) fn edit_refusal<E>(
    answer: Result<Result<(), dilla_client::ClientError>, E>,
) -> Option<String> {
    let code = super::actions::failure_code(&answer)?;
    Some(if code == "E_UMK_CHANGED" {
        crate::strings::t("privacy.changed").to_owned()
    } else {
        crate::strings::tf("shell.banner.commandError", &[("code", &code)])
    })
}

/// Conversation.tsx's edit rule, from `state` now: the composer's broadcast right in `channel` and the roles offered plus
/// every role `body` already names.
pub(crate) fn edit_rights(
    state: &dilla_client::state::AppState,
    channel: ChannelId,
    body: &str,
    usernames: &[&str],
) -> (bool, Vec<MentionRole>) {
    let (broadcast, roles) = crate::screens::composer::mention_rights(state, Some(channel));
    let offered = edit_roles(&roles, broadcast, body);
    (broadcast, mention_roles(&offered, usernames))
}

impl Editing {
    /// The text as it will be sent: names encoded back to their tokens. The rights are the conversation's now, as the web
    /// recomputes them on every render (review IJ m2): bits read after the editor opened apply to its save.
    pub fn encoded(&self, cx: &App) -> String {
        let (broadcast, roles, channels) = match &self.client {
            Some(client) => {
                let state = client.state().borrow().clone();
                let names: Vec<&str> = self.usernames.iter().map(String::as_str).collect();
                let (broadcast, roles) = edit_rights(&state, self.channel, &self.body, &names);
                let community = state.channel(self.channel).map(|c| c.community_id);
                (broadcast, roles, channel_links(&state, community))
            }
            None => (self.broadcast, self.roles.clone(), Vec::new()),
        };
        let value = self.input.read(cx).value();
        let text = encode_mentions(
            &super::shortcodes::encode_emoji(&value, &self.picks),
            &self.members,
            broadcast,
            &roles,
        );
        encode_channels(&text, &channels)
    }

    /// Whether the person changed the text.
    fn changed(&self, cx: &App) -> bool {
        self.input.read(cx).value().as_ref() != self.opened
    }

    /// What the editor draws.
    pub fn open(&self, cx: &App) -> super::editor::Open {
        super::editor::Open {
            input: self.input.clone(),
            used: self.used(cx),
            gone: self.gone,
        }
    }

    /// The budget used, in UTF-8 bytes of the encoded text (the web's `measure`).
    pub fn used(&self, cx: &App) -> usize {
        self.encoded(cx).len()
    }
}

/// A delete waiting for its confirmation.
#[derive(Clone, Copy)]
pub struct Deleting {
    pub channel: ChannelId,
    pub msg: MessageId,
}

/// Where a moderated removal is (manual-removal.ts `ManualRemovalPhase`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModPhase {
    /// The reason is asked for.
    Confirm,
    Sending,
    /// The removal's and its evidence's outcome is shown, with a retry while either is not settled.
    Result,
    /// The message was gone already: there is nothing left to ask, and the dialog only closes.
    Gone,
}

/// A moderated removal of another person's message (Conversation.tsx `moderateFor`): the dialog while `open`, then, once
/// closed on an unsettled result, the status line with its retry. The excerpt is plaintext of the message, shown and never
/// sent; it and the reason as sent are held in [`Zeroizing`] buffers. The field's own text goes with the entity when the
/// removal is let go. No `Debug`: it holds all of them.
pub struct Moderating {
    pub channel: ChannelId,
    pub community: CommunityId,
    pub msg: MessageId,
    pub seq: u64,
    /// `#general`.
    pub place: String,
    pub subject: RemovalSubject,
    /// Who wrote the message, and its time in the log: all that names it once it is removed.
    pub(super) author: String,
    pub(super) time: String,
    /// The text as the dialog drew it, and nothing read later: this is what a press removes. Empty for a file.
    body: Zeroizing<String>,
    /// The start of [`Self::body`]; `None` for a file, and once the message is gone.
    pub excerpt: Option<Zeroizing<String>>,
    pub(super) edited: Edited,
    /// The reason as sent (kept for "Try again"); empty until the removal is sent.
    pub sent_reason: Zeroizing<String>,
    /// What the last request says of the log.
    #[cfg(test)]
    pub sent_logged: Option<bool>,
    /// What the dialog said when it was sent: whether a moderation log keeps the reason.
    pub(crate) logged: LogSaid,
    pub reason: Entity<TextareaState>,
    pub phase: ModPhase,
    pub removal: Option<Removal>,
    pub proof: Option<[u8; 16]>,
    /// What became of the reason; `None` while it is on its way.
    pub evidence: Option<Evidence>,
    /// An answer about the reason was lost, so the log may have it.
    doubt: bool,
    /// What the client says of its files that stay on the host ([`MessageUi::note_kept`]).
    pub(super) kept: Option<KeptFiles>,
    /// Why the last attempt was refused, said under the message's excerpt until the reason is changed or sent again. One that
    /// no other reason mends stays ([`Moderating::stays`]).
    pub refused: Option<Refusal>,
    /// The dialog is open (`moderateDialogOpen`); closed on an unsettled result, the status line shows instead.
    pub open: bool,
    client: Option<Rc<Client>>,
    /// The message's row, which gets the focus back.
    back: Option<FocusHandle>,
    /// The one line of the wait, while both buttons are off.
    pub(super) text: FocusHandle,
    /// The note that the message was edited.
    pub(super) note: FocusHandle,
    pub(super) cancel: FocusHandle,
    /// Remove, or the one button of a result.
    pub(super) act: FocusHandle,
    /// What was last read out of the room for the reason.
    room: Room,
    /// The reason's typing, which clears [`Moderating::refused`].
    _typed: Subscription,
}

/// How a removal in a drawn world ends.
#[cfg(feature = "automation")]
#[derive(Clone, Copy)]
pub(crate) enum TestEnd {
    Answered(RemovalOutcome),
    /// It is accepted, and its reason is on its way for good.
    Accepted,
    /// The first for a message at an odd place, the second at an even one.
    InTurn(RemovalOutcome, RemovalOutcome),
}

/// How much the reason still takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Room {
    Enough,
    /// About this many characters like those typed.
    For(usize),
    Full,
    /// It is longer than that, and Remove is off.
    Over,
}

impl Room {
    /// It is said from this many bytes left.
    const NEAR: usize = 200;

    pub fn of(reason: &str) -> Self {
        let used = reason.len();
        match REMOVAL_REASON_MAX_BYTES.checked_sub(used) {
            None => Self::Over,
            Some(0) => Self::Full,
            Some(left) if left > Self::NEAR => Self::Enough,
            // A last byte still takes a plain letter.
            Some(left) => Self::For((left * reason.chars().count() / used).max(1)),
        }
    }

    pub fn said(self) -> String {
        match self {
            Self::Enough => String::new(),
            Self::For(1) => t("shell.moderation.reason.room.one").to_owned(),
            Self::For(n) => tf("shell.moderation.reason.room", &[("n", &n.to_string())]),
            Self::Full | Self::Over => t("shell.moderation.reason.full").to_owned(),
        }
    }
}

/// What a dialog removes.
pub enum RemovalSubject {
    Message(FilesOf),
    File(FileSubject),
}

/// One file of the message, in the words of the dialog. No `Debug` of its name: that is the author's word.
pub struct FileSubject {
    pub index: u32,
    pub name: Zeroizing<String>,
    pub size: String,
    /// Whose message it is in.
    pub author: String,
    /// The button of its menu: the focus goes back there while the file stands.
    button: FocusHandle,
}

impl std::fmt::Debug for RemovalSubject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Message(_) => "Message",
            Self::File(_) => "File",
        })
    }
}

/// What becomes of a removed message's files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilesOf {
    /// It has none.
    None,
    GoToo,
    /// The host is too old to delete them: the author's app does it later.
    Stay,
}

/// The start of `item`'s text as its row shows it (names, no bidi or control characters). A spoiler stays hidden here too:
/// it reads as one word.
fn excerpt_of(state: &AppState, channel: ChannelId, item: &TimelineItem) -> Zeroizing<String> {
    let plain = Zeroizing::new(super::mentions::preview_text(
        state,
        Some(channel),
        None,
        &item.body,
    ));
    Zeroizing::new(crate::screens::threads::excerpt(&plain))
}

#[cfg(feature = "automation")]
thread_local! {
    static TEST_END: std::cell::Cell<Option<TestEnd>> = const { std::cell::Cell::new(None) };
}

/// How every removal of this thread without a client ends (fixtures only).
#[cfg(feature = "automation")]
pub(crate) fn set_test_end(end: Option<TestEnd>) {
    TEST_END.set(end);
}

impl Moderating {
    pub(super) fn file(&self) -> Option<&FileSubject> {
        match &self.subject {
            RemovalSubject::File(file) => Some(file),
            RemovalSubject::Message(_) => None,
        }
    }

    /// The strings key that says of a file what `key` says of a message.
    pub(super) fn word(&self, key: &'static str) -> &'static str {
        if self.file().is_none() {
            return key;
        }
        match key {
            "shell.moderation.removeTitle" => "shell.moderation.removeTitle.file",
            "shell.moderation.doneTitle" => "shell.moderation.doneTitle.file",
            "shell.moderation.removed" => "shell.moderation.removed.file",
            "shell.moderation.reason.kept" => "shell.moderation.reason.kept.file",
            "shell.moderation.reason.noLog" => "shell.moderation.reason.noLog.file",
            "shell.moderation.reason.shorten" => "shell.moderation.reason.shorten.file",
            "shell.moderation.removalUnknown" => "shell.moderation.removalUnknown.file",
            "shell.moderation.refusedNotAllowed" => "shell.moderation.refusedNotAllowed.file",
            "shell.moderation.refusedGone" => "shell.moderation.refusedGone.file",
            "shell.moderation.refusedClock" => "shell.moderation.refusedClock.file",
            both => both,
        }
    }

    /// What has the focus once the dialog is closed: the file's button while the file stands, else the message's row.
    fn back(&self) -> Option<&FocusHandle> {
        let went = self.phase == ModPhase::Gone || self.removal == Some(Removal::Accepted);
        let button = self.file().filter(|_| !went).map(|f| &f.button);
        button.or(self.back.as_ref())
    }

    #[cfg(test)]
    pub(super) fn set_back(&mut self, row: FocusHandle) {
        self.back = Some(row);
    }

    /// The reason typed so far.
    pub fn reason_text(&self, cx: &App) -> Zeroizing<String> {
        Zeroizing::new(self.reason.read(cx).value().to_string())
    }

    /// Conversation.tsx: Remove acts on a non-blank reason of at most 1024 bytes. Where no log keeps one, none is needed.
    pub fn can_remove(&self, cx: &App) -> bool {
        let reason = !self.logged.logged() || removal_reason_ok(&self.reason_text(cx));
        self.edited != Edited::Waiting && !self.stays() && reason
    }

    /// The file cannot be removed by itself, whatever the reason.
    pub(super) fn stays(&self) -> bool {
        use Refusal::{NotTheAuthors, ShownElsewhere};
        matches!(self.refused, Some(NotTheAuthors | ShownElsewhere))
    }

    /// Which dialog it is: an answer can come after another one took its place.
    pub(super) fn id(&self) -> EntityId {
        self.reason.entity_id()
    }

    /// That the message was edited while the dialog was open.
    pub(super) fn note(&self) -> Option<&'static str> {
        match self.edited {
            Edited::No => None,
            Edited::Waiting => Some("shell.moderation.changed.waiting"),
            Edited::Shown => Some("shell.moderation.changed"),
        }
    }

    /// What the result says of the message or the file.
    pub fn result_key(&self) -> &'static str {
        self.word(match self.removal {
            Some(Removal::Accepted) => "shell.moderation.removed",
            _ => "shell.moderation.removalUnknown",
        })
    }

    /// And of the reason, once it is removed.
    pub fn reason_key(&self) -> Option<&'static str> {
        if self.removal != Some(Removal::Accepted) {
            return None;
        }
        Some(match self.evidence {
            // Nobody was asked for one.
            _ if !self.logged.logged() => "shell.moderation.reason.noLog.unasked",
            None => "shell.moderation.evidenceSending",
            Some(Evidence::Accepted) => "shell.moderation.evidenceSent",
            Some(Evidence::Pending) => "shell.moderation.evidencePending",
            Some(Evidence::Rejected) => "shell.moderation.evidenceRejected",
            Some(Evidence::NoBot) => self.word("shell.moderation.reason.noLog"),
            Some(Evidence::Unknown) => "shell.moderation.evidenceUnknown",
        })
    }

    /// The result's action: Done once the evidence is stored, else the retry that fits.
    pub fn retry_key(&self) -> &'static str {
        if self.removal == Some(Removal::Unknown) {
            "shell.moderation.retryRemoval"
        } else {
            "shell.moderation.retryEvidence"
        }
    }

    /// Nothing is left to do: the reason is in the log, or it never gets there.
    pub fn settled(&self) -> bool {
        use Evidence::{Accepted, NoBot, Rejected};
        let ended = matches!(self.evidence, Some(Accepted | NoBot | Rejected));
        self.removal == Some(Removal::Accepted) && (ended || !self.logged.logged())
    }

    /// It is removed, and the reason goes to the log without the person.
    pub fn under_way(&self) -> bool {
        self.removal == Some(Removal::Accepted) && self.evidence.is_none() && !self.settled()
    }

    /// The dialog is closed, and the person has to hear how it ended.
    pub(super) fn untold(&self) -> bool {
        !self.open && self.phase == ModPhase::Result && !self.under_way()
    }

    /// It is removed, and its reason is not in the log, or that is not known: the box under the log names it.
    pub(super) fn reason_missing(&self) -> bool {
        let there = self.evidence == Some(Evidence::Accepted);
        self.untold() && self.removal == Some(Removal::Accepted) && !there && self.logged.logged()
    }

    /// `answer` about the reason, in the light of those before: once one was lost the log may have it, and only the answer that
    /// it does ends that.
    fn weighed(&self, answer: Evidence) -> Evidence {
        match answer {
            Evidence::Accepted => answer,
            _ if self.doubt => Evidence::Unknown,
            _ => answer,
        }
    }

    /// Takes in an answer about the reason of what is removed.
    fn hears(&mut self, answer: Evidence) {
        self.evidence = Some(self.weighed(answer));
        self.doubt = self.evidence == Some(Evidence::Unknown);
    }

    /// What became of a reason that the person was told is on its way or not confirmed, if `reasons` has it.
    fn ended(&self, reasons: &[ReasonEnd]) -> Option<Evidence> {
        let removed = self.phase == ModPhase::Result && self.removal == Some(Removal::Accepted);
        let proof = self.proof.filter(|_| removed && !self.settled())?;
        let told = reasons.iter().find(|r| r.proof == proof)?.evidence;
        if told == Evidence::Unknown && self.evidence.is_none() {
            // Of an earlier try; this one is on its way.
            return None;
        }
        let ended = self.weighed(told);
        (self.evidence != Some(ended)).then_some(ended)
    }

    /// The request goes out. Both buttons are off meanwhile, so the focus is on the one line.
    pub(super) fn wait(&mut self, window: &mut Window, cx: &mut App) {
        self.phase = ModPhase::Sending;
        self.text.focus(window, cx);
    }

    /// [`Self::take`], and the focus goes to the way on; to Cancel while Remove can do nothing. What is said of the reason
    /// later leaves the focus where it is.
    fn answered(&mut self, outcome: RemovalOutcome, window: &mut Window, cx: &mut App) {
        let waited = self.phase == ModPhase::Sending;
        self.take(outcome);
        if !waited {
            return;
        }
        let on = match self.edited {
            Edited::Waiting => &self.cancel,
            _ if self.stays() => &self.cancel,
            _ => &self.act,
        };
        on.focus(window, cx);
    }

    /// The message is gone: that ends the dialog, and the words are not shown any longer.
    fn gone(&mut self) {
        self.phase = ModPhase::Gone;
        self.edited = Edited::No;
        self.refused = Some(Refusal::Gone);
        self.excerpt = None;
        self.body = Zeroizing::default();
    }

    /// The answer of the attempt being sent. An accepted or unknown outcome is shown as the result; a refusal goes back to
    /// the reason and says why. One that comes while this dialog sends nothing belongs to a dialog it replaced: ignored.
    ///
    /// What was removed stays so: after that, an answer says something of the reason alone.
    pub(super) fn take(&mut self, outcome: RemovalOutcome) {
        if self.removal == Some(Removal::Accepted) && outcome.removal != Removal::Accepted {
            if self.phase == ModPhase::Sending || self.evidence.is_none() {
                self.phase = ModPhase::Result;
                self.hears(Evidence::Unknown);
            }
            return;
        }
        if let Removal::Rejected(why) = outcome.removal {
            if self.phase != ModPhase::Sending {
                return;
            }
            self.phase = ModPhase::Confirm;
            match why {
                Refusal::Changed => self.edited = Edited::Waiting,
                Refusal::Gone => self.gone(),
                why => self.refused = Some(why),
            }
            self.removal = None;
            self.proof = None;
            self.evidence = None;
            return;
        }
        self.phase = ModPhase::Result;
        self.removal = Some(outcome.removal);
        self.proof = Some(outcome.proof_request_id);
        if outcome.removal == Removal::Accepted {
            self.hears(outcome.evidence);
        } else {
            // Nothing was sent to the log yet.
            self.evidence = Some(outcome.evidence);
        }
    }
}

/// What a `<#id>` pill's click or Enter calls with its channel ([`MessageUi::open_channel`]).
pub type OnOpenChannel = Rc<dyn Fn(ChannelId, &mut gpui::App)>;

/// Opens the message of the channel: loads the log back to it, no further than the time in unix seconds.
pub type OnOpenMessage = Rc<dyn Fn(ChannelId, MessageId, u64, &mut gpui::App)>;

/// The one loop that reads `channel`'s pins until none of `msgs`, unpinned in its dialog, is among them. Dropping it ends
/// the loop.
struct Unpinning {
    channel: ChannelId,
    msgs: Vec<MessageId>,
    _reads: Task<()>,
}

#[derive(Default)]
pub struct MessageUi {
    /// The open editors, by their row's key.
    pub editing: std::collections::BTreeMap<String, Editing>,
    pub deleting: Option<Deleting>,
    /// The delete confirmation was sent and is not answered yet: its confirm is busy and a second press is ignored.
    pub deleting_busy: bool,
    /// The moderated removal asked for, being sent, or with its result.
    pub moderating: Option<Moderating>,
    /// Removals before that one whose end was not told yet, the oldest first. Each keeps its own answer.
    pub(super) earlier: Vec<Moderating>,
    /// The removed messages whose files that stay the person was told of here.
    pub(super) told_of_files: Vec<KeptFiles>,
    /// The message asked about in the report dialog.
    pub reporting: Option<super::report::Reporting>,
    /// The row whose "more" menu is open.
    pub menu: Option<String>,
    /// The channel whose pins dialog is open.
    pub pins: Option<ChannelId>,
    /// The channels whose pins read failed while their dialog was open (shown as an error with Retry, like `bans_error`).
    pub pins_error: std::collections::HashSet<ChannelId>,
    /// Which read of a channel's pins is the current one: bumped by open, close and retry, so a late answer of an
    /// earlier read records nothing.
    pins_token: HashMap<ChannelId, u64>,
    /// The reads after an Unpin in the pins dialog ([`read_until_unpinned`]).
    unpinning: Option<Unpinning>,
    /// The row a jump flashes, and since when: the flash starts at the row's first draw (the log may need frames to bring
    /// the row in), not at the jump.
    pub flash: Option<(String, Option<Instant>)>,
    /// Which jump the flash is: a new jump to the same row starts its animation again.
    pub flash_seq: u64,
    /// A row the log still has to scroll into view (a jump from the pins or a reply).
    pub jump: Option<String>,
    /// The pending [`MessageUi::jump`] puts its row in the middle of the log and takes the focus (a search hit,
    /// Shell.tsx:1788-1793), instead of near the top with a flash.
    pub centre: bool,
    /// What the timeline was last drawn with: the dialogs (drawn over the whole window by the shell's overlays) read it.
    pub ctx: Option<SlotCx>,
    /// The log's focus: PageUp and PageDown act while it holds the focus.
    pub log_focus: Option<gpui::FocusHandle>,
    /// The focus of each file that has a menu, by its message's key and its place there (kept as [`Self::row_focus`]).
    pub file_focus: HashMap<(String, u32), crate::screens::attachments::file_menu::FileFocus>,
    /// A file's open menu.
    pub file_menu: Option<crate::screens::attachments::file_menu::FileMenu>,
    /// The box of the reasons that did not reach the moderation log.
    pub(super) reasons: super::removal::ReasonsBox,
    /// What the log says of restored history when it is asked.
    pub restored: crate::screens::restored::RestoredNote,
    /// The log's active row (Conversation.tsx `activeKey`): the row that is the log's one tab stop; the newest when
    /// it is `None` or no longer in the log.
    pub active: Option<String>,
    /// The log mounts in this frame ([`MessageUi::keep_focus`]).
    pub mounting: bool,
    /// Each row's focus handle, by the message's key (kept while the row is in the log).
    pub row_focus: std::collections::HashMap<String, gpui::FocusHandle>,
    /// A row the arrow keys moved to that the log still has to bring into view (no flash, the least scroll).
    pub reveal: Option<String>,
    /// The blocked people's messages shown by a press on "Blocked message — show", by row key: only those rows, only
    /// while this view is open (the log mounting anew forgets them).
    pub revealed: std::collections::HashSet<String>,
    /// The channel this view opened and its newest loaded `seq` then (`None` until its rows load): a mention after it
    /// is tinted while the view stays open, in a channel that had no read marker too. Leaving the channel clears it.
    pub opened: Option<(ChannelId, u64)>,
    /// The conversation's notice and the channel it is about (Conversation.tsx `notice`): a jump to a message the log
    /// has not loaded says so.
    notice: Option<(ChannelId, &'static str)>,
    /// The log's first row and its scrolled height when it was last drawn (MessageLog.tsx `prevFirst`, `prevHeight`):
    /// a new first row is earlier rows put in front, and the offset moves by the added height.
    pub prev_first: Option<String>,
    pub prev_height: f32,
    /// The channel whose "load earlier" is being read (Shell.tsx `loadingEarlier`): its log is busy meanwhile.
    pub loading_earlier: Option<ChannelId>,
    /// Task 36c: the log's mount (Conversation.tsx `key={logKey}`: the channel and whether its timeline is read), when it
    /// mounted, whether its first paint is still to come, and when each row entered. The rows are not all drawn, so a row's
    /// entrance cannot live in its element state (it would play again when the row scrolls back into the drawn range).
    pub log: LogEntrances<(ChannelId, bool)>,
    /// Desktop polish 1, Task 2: each plain row's body parts and height, so a draw of an unchanged row parses nothing.
    pub rows: RowMemo,
    /// Live bug T11: the bodies' links (their focus, their open menu) and the code cards' "Copied".
    pub links: super::links::LinkUi,
    /// A message row's open context menu (right-click, Shift+F10): the row and where it floats.
    pub row_menu: Option<super::row_menu::RowMenu>,
    /// The focus in the log arrived by keyboard (latched; GPUI's own modality flips to Mouse on every mouse move). Only
    /// the log's: the thread pane keeps its own.
    pub log_keyboard_focus: bool,
    /// The same latch for the thread pane's rows (Ruling R7: neither surface writes the other's).
    pub pane_keyboard_focus: bool,
    /// The row the last frame drew with the focus ring (test seam; no text).
    pub ringed: Option<String>,
    /// The thread pane's row the last frame drew with the focus ring (test seam; no text).
    pub pane_ringed: Option<String>,
    /// The subscriptions of [`MessageUi::latch_on_focus_in`] and [`MessageUi::keep_focus`].
    focus_in: Vec<Subscription>,
    /// The window's one text selection (Decisions D7, D11), in the log or a thread pane. It holds keys and offsets, no
    /// text; selecting alone never writes the clipboard (D9).
    pub selection: Option<LogSelection>,
    /// Where the last frame drew the panes and rows that select text ([`Geometry::begin_frame`] each frame).
    pub(crate) geometry: Rc<RefCell<Geometry>>,
    /// A Shift+press's selection, kept aside by [`super::selection::clear_on_press`] for
    /// [`super::selection::press`] to extend.
    pub(crate) shift_from: Option<LogSelection>,
    /// The last pointer position of a drag (window px): the autoscroll resolves it again each frame.
    pub(crate) drag_at: Option<gpui::Point<gpui::Pixels>>,
    /// A drag's autoscroll moved the log: the log asks its host again whether it follows its end.
    pub(crate) drag_scrolled: bool,
    /// What a `<#id>` pill's click or Enter does: the shell's `select` (set each time the shell draws the log; `None`
    /// before, and in a fixture drawn without a shell, where a pill opens nothing).
    pub open_channel: Option<OnOpenChannel>,
    /// What "Go to message" of a case in the moderation log does: the shell's `open_case`, set as `open_channel` is.
    pub open_message: Option<OnOpenMessage>,
}

/// Writers (b) and (c) of a surface's keyboard-focus latch (`field`) on `el`: a navigation key sets it, a mouse press
/// clears it. Any other key (Ctrl+C, a letter) leaves it as it is.
pub(crate) fn latch_modality<E: gpui::InteractiveElement>(
    el: E,
    ui: &Entity<MessageUi>,
    field: fn(&mut MessageUi) -> &mut bool,
) -> E {
    let (down, press) = (ui.clone(), ui.clone());
    el.capture_key_down(move |event, window, cx| {
        let k = &event.keystroke;
        let m = k.modifiers;
        let nav = matches!(
            k.key.as_str(),
            "tab" | "up" | "down" | "home" | "end" | "escape"
        ) && !(m.control || m.alt || m.platform);
        if nav {
            set_latch(&down, field, true, window, cx);
        }
    })
    .capture_any_mouse_down(move |_, window, cx| set_latch(&press, field, false, window, cx))
}

fn set_latch(
    ui: &Entity<MessageUi>,
    field: fn(&mut MessageUi) -> &mut bool,
    on: bool,
    window: &mut Window,
    cx: &mut App,
) {
    if ui.update(cx, |u, _| std::mem::replace(field(u), on) != on) {
        window.refresh();
    }
}

/// A row's remembered body: its parts and its height, and what they were made from. The row is found by `item.key`; the
/// rest of its key (`body`, `names`, `width`) is checked against the row's now, and a mismatch makes the parts again.
struct RowEntry {
    /// The body's fingerprint ([`RowMemo::body_print`]).
    body: u64,
    /// The conversation's names ([`RowMemo::names_print`]) the parts' mention pills were resolved with; `None` when the
    /// body names nobody, so a renamed member never makes it again.
    names: Option<u64>,
    width: u32,
    /// The draw that last used it ([`RowMemo::begin`]).
    used: u64,
    parts: Rc<Vec<Body>>,
    height: f32,
}

#[derive(Default)]
struct RowMemoInner {
    channel: Option<ChannelId>,
    frame: u64,
    rows: HashMap<String, RowEntry>,
}

thread_local! {
    /// Every window's row memo, so [`forget_row_memos`] reaches them without a window (`messages::forget_memos`).
    static ROW_MEMOS: RefCell<Vec<Weak<RefCell<RowMemoInner>>>> = const { RefCell::new(Vec::new()) };
}

/// One window's memo of its log's plain rows (desktop polish 1, Task 2): a row is keyed by `(item.key, body fingerprint,
/// names, width)` and holds its parts and height. It holds decrypted text, so a release empties it
/// ([`forget_row_memos`]), and it never appears in a log: it has no Debug, and nothing reads its keys or values out but
/// the log's draw. It keeps at most twice the loaded rows and forgets everything when the channel changes.
#[derive(Clone)]
pub struct RowMemo(Rc<RefCell<RowMemoInner>>);

impl Default for RowMemo {
    fn default() -> Self {
        let inner = Rc::new(RefCell::new(RowMemoInner::default()));
        ROW_MEMOS.with(|all| {
            let mut all = all.borrow_mut();
            all.retain(|m| m.strong_count() > 0);
            all.push(Rc::downgrade(&inner));
        });
        Self(inner)
    }
}

/// The hasher of the memo's fingerprints: keyed at random once per process, so no sender can make an edited body
/// collide with the text it replaced.
fn prints() -> &'static RandomState {
    static KEYS: OnceLock<RandomState> = OnceLock::new();
    KEYS.get_or_init(RandomState::new)
}

impl RowMemo {
    /// The fingerprint of a row's body: its text, its state's variant and whether it mentions the viewer.
    pub fn body_print(item: &TimelineItem) -> u64 {
        let mut h = prints().build_hasher();
        item.body.hash(&mut h);
        std::mem::discriminant(&item.state).hash(&mut h);
        item.mention.hash(&mut h);
        h.finish()
    }

    /// The fingerprint of what a pill is named from: each person's id and names, the viewer's own, and each channel's
    /// label as a `<#id>` pill resolves it (`None` for one the viewer may not open), so a rename or a change of what the
    /// viewer may see makes the rows again.
    pub fn names_print(
        members: &[Member],
        me: Option<UserId>,
        my_name: &str,
        channels: &[(ChannelId, Option<String>)],
    ) -> u64 {
        let mut h = prints().build_hasher();
        for m in members {
            m.user_id.0.hash(&mut h);
            m.display.hash(&mut h);
            m.username.hash(&mut h);
        }
        me.map(|u| u.0).hash(&mut h);
        my_name.hash(&mut h);
        for (id, label) in channels {
            id.0.hash(&mut h);
            label.hash(&mut h);
        }
        h.finish()
    }

    /// The fingerprint of what a custom emoji in a message of `community` shows: each catalog entry's id, name and whether its
    /// picture is held or bad, and the count of pictures the runtime has decoded, so a row with an emoji is made again when
    /// one is added, renamed, removed or its picture lands.
    pub fn emoji_print(state: &dilla_client::state::AppState, community: CommunityId) -> u64 {
        let mut h = prints().build_hasher();
        for e in state.emoji.catalogs.get(&community).into_iter().flatten() {
            e.id.hash(&mut h);
            e.shown.hash(&mut h);
            e.ready.hash(&mut h);
            e.bad.hash(&mut h);
        }
        state.emoji.decoded.hash(&mut h);
        h.finish()
    }

    /// A draw of `channel`'s log starts: another channel's rows are forgotten.
    pub fn begin(&self, channel: ChannelId) {
        let mut m = self.0.borrow_mut();
        if m.channel != Some(channel) {
            m.rows = HashMap::new();
            m.channel = Some(channel);
        }
        m.frame += 1;
    }

    /// The row `key`'s parts and height: the remembered ones while its body, the names it uses and the width are the
    /// same, else `make`'s (parts, whether they name anyone, height), remembered.
    pub fn row(
        &self,
        key: &str,
        body: u64,
        names: u64,
        width: f32,
        make: impl FnOnce() -> (Vec<Body>, bool, f32),
    ) -> (Rc<Vec<Body>>, f32) {
        let width = width.to_bits();
        let mut m = self.0.borrow_mut();
        let frame = m.frame;
        if let Some(e) = m.rows.get_mut(key)
            && e.body == body
            && e.width == width
            && e.names.is_none_or(|n| n == names)
        {
            e.used = frame;
            return (e.parts.clone(), e.height);
        }
        // `make` runs with the memo let go.
        drop(m);
        let (parts, named, height) = make();
        let parts = Rc::new(parts);
        self.0.borrow_mut().rows.insert(
            key.to_owned(),
            RowEntry {
                body,
                names: named.then_some(names),
                width,
                used: frame,
                parts: parts.clone(),
                height,
            },
        );
        (parts, height)
    }

    /// The draw is over with `loaded` rows in the log: past twice that, only the rows this draw used are kept.
    pub fn end(&self, loaded: usize) {
        let mut m = self.0.borrow_mut();
        if m.rows.len() > 2 * loaded {
            let frame = m.frame;
            m.rows.retain(|_, e| e.used == frame);
        }
    }

    /// How many rows it holds.
    pub fn len(&self) -> usize {
        self.0.borrow().rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Forgets every row.
    pub fn clear(&self) {
        let mut m = self.0.borrow_mut();
        m.rows = HashMap::new();
        m.channel = None;
    }
}

/// Empties every window's row memo (`messages::forget_memos`, on release): their keys and values are decrypted bodies.
pub fn forget_row_memos() {
    ROW_MEMOS.with(|all| {
        let mut all = all.borrow_mut();
        all.retain(|m| m.strong_count() > 0);
        for m in all.iter().filter_map(Weak::upgrade) {
            RowMemo(m).clear();
        }
    });
}

/// A message log's entrances: its mount (the web's `key={logKey}`: Conversation.tsx:394 for the channel's log, Shell.tsx:2257
/// `key={rootMsgId}` for a thread's) and when each row entered. The rows are not all drawn, so a row's entrance cannot live
/// in its element state (it would play again when the row scrolls back into the drawn range).
#[derive(Debug)]
pub struct LogEntrances<K> {
    mount: Option<LogMount<K>>,
    entrances: dilla_desktop_ui::motion::Entrances<String>,
}

impl<K> Default for LogEntrances<K> {
    fn default() -> Self {
        Self {
            mount: None,
            entrances: Default::default(),
        }
    }
}

/// The log's mount: its key, and when it mounted.
#[derive(Clone, Copy, Debug, PartialEq)]
struct LogMount<K> {
    key: K,
    at: Instant,
    /// The first paint's rows have not been staggered yet (MessageLog.tsx's mount effect runs once).
    fresh: bool,
}

/// MessageLog.tsx `STAGGER_ROWS`: how many of the log's last rows the first paint staggers.
pub const STAGGER_ROWS: usize = 20;

/// What the open log's entrances ask of this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LogMotion {
    /// The log's own fade and rise (`d-log-fade`, `d-log-rise`): its opacity and its offset down in px; `None` once over.
    pub log: Option<(f32, f32)>,
    /// Some entrance, the log's or a row's, is still running: the log asks for another frame.
    pub running: bool,
    /// The log mounted anew this frame: what lives in its rows (cards, chips, voters) enters again too.
    pub remounted: bool,
}

impl LogMotion {
    /// Nothing enters (reduced motion, or the end state).
    pub const STILL: Self = Self {
        log: None,
        running: false,
        remounted: false,
    };
}

/// MessageLog.tsx's first-paint stagger: the log's last [`STAGGER_ROWS`] rows take `--d-enter-i` 0, 1, 2... in order, each
/// delayed by that many `--duration-stagger`; the rows before them, and every row that arrives later, have none.
pub fn stagger(keys: &[String], first_paint: bool) -> Vec<(String, Duration)> {
    let from = keys.len().saturating_sub(STAGGER_ROWS);
    keys.iter()
        .enumerate()
        .map(|(n, key)| {
            let delay = if first_paint && n >= from {
                dilla_desktop_ui::tokens::motion::STAGGER * (n - from) as u32
            } else {
                Duration::ZERO
            };
            (key.clone(), delay)
        })
        .collect()
}

impl<K: Copy + PartialEq> LogEntrances<K> {
    /// The log is drawn at `now` for `key` with the rows `order`: a new key mounts it anew; every row new to the log enters
    /// now, the first paint staggered ([`stagger`]). With `reduced` (or the web's zeroed durations) nothing enters.
    pub fn enter(&mut self, key: K, order: &[String], now: Instant, reduced: bool) -> LogMotion {
        use dilla_desktop_ui::motion;
        use dilla_desktop_ui::tokens::motion as token;
        // Reduced motion draws every entrance finished; the rows and the mount are still taken in as long past, so that
        // turning motion on later plays nothing back.
        let long_ago = now.checked_sub(Duration::from_secs(3600)).unwrap_or(now);
        let (at, fresh) = if reduced {
            (long_ago, false)
        } else {
            (now, true)
        };
        let remounted = self.mount.is_none_or(|m| m.key != key);
        if remounted {
            self.mount = Some(LogMount { key, at, fresh });
            self.entrances.clear();
        }
        let mount = self.mount.as_mut().expect("just mounted");
        let first_paint = std::mem::take(&mut mount.fresh);
        // A message that was on its way is in the outbox now, under a key of its own: its row goes on, it does not enter
        // a second time.
        let queued = self
            .entrances
            .keys()
            .find(|k| sending::is_row(k) && !order.contains(k))
            .cloned();
        let since = queued.and_then(|k| Some(self.entrances.of(&k, now)?.0));
        let entered = since.and_then(|since| now.checked_sub(since));
        let seen = if reduced {
            long_ago
        } else {
            entered.unwrap_or(now)
        };
        let rows = self
            .entrances
            .sync(stagger(order, first_paint), seen, token::ENTER);
        if reduced {
            return LogMotion {
                remounted,
                ..LogMotion::STILL
            };
        }
        let since = now.saturating_duration_since(mount.at);
        let log_over = since >= token::SWITCH.max(token::SWITCH_RISE);
        LogMotion {
            log: (!log_over).then(|| motion::log_at(since)),
            running: rows || !log_over,
            remounted,
        }
    }

    /// Whether drawing the log for `key` mounts it anew (the first draw, another key, or after [`Self::unmount`]).
    pub fn remounts(&self, key: K) -> bool {
        self.mount.is_none_or(|m| m.key != key)
    }

    /// How long `key` (a row) has been entering at `now`, and its delay.
    pub fn of(&self, key: &str, now: Instant) -> Option<(Duration, Duration)> {
        self.entrances.of(&key.to_owned(), now)
    }

    /// The log is not on screen (a stage took its place, the pane closed): the web unmounts it, so the next draw mounts it
    /// anew.
    pub fn unmount(&mut self) {
        self.mount = None;
        self.entrances.clear();
    }
}

/// The window's message state as a view draws it.
struct Drawn {
    ui: Entity<MessageUi>,
    _redraw: Subscription,
}

/// The window's message state, created on first use. Notifying it redraws the view that drew the timeline. It outlives the
/// frames that do not draw the shell (the settings are open): the log mounts anew after them, and what the person typed
/// is there. One whose client was let go ([`release`]) has no context any more, and the next shell gets its own.
pub fn ui(window: &mut Window, cx: &mut App) -> Entity<MessageUi> {
    let drawn = window.use_keyed_state("messages-ui", cx, |window, cx| {
        let kept = handle(window, cx).filter(|ui| ui.read(cx).ctx.is_some());
        let ui = match kept {
            Some(ui) => {
                ui.update(cx, |u, _| u.unmount_log());
                ui
            }
            None => cx.new(|_| MessageUi::default()),
        };
        let id = window.window_handle().window_id();
        crate::per_window::set(id, Some(UiHandle(ui.clone())), cx);
        Drawn {
            _redraw: cx.observe(&ui, |_, _, cx| cx.notify()),
            ui,
        }
    });
    drawn.read(cx).ui.clone()
}

/// Tests: `window`'s message state, made outside a frame.
#[cfg(test)]
pub(crate) fn ui_for_test(window: gpui::WindowId, cx: &mut App) -> Entity<MessageUi> {
    let e = cx.new(|_| MessageUi::default());
    crate::per_window::set(window, Some(UiHandle(e.clone())), cx);
    e
}

/// Each window's message state (final review sweep: per window; release walks them all).
#[derive(Clone)]
struct UiHandle(Entity<MessageUi>);

/// Lets go of `client` (Forget, sign-out: `crate::release::release_client`): the context the dialogs read and an open
/// editor that holds it go.
pub fn release(client: &Rc<Client>, cx: &mut App) {
    // What a signed-out account revealed is not kept for the next.
    if cx.has_global::<super::spoilers::Revealed>() {
        cx.global_mut::<super::spoilers::Revealed>().forget();
    }
    let mut handles = Vec::new();
    crate::per_window::each_mut::<UiHandle>(cx, |_, h| handles.push(h.clone()));
    let holds = |c: &Option<Rc<Client>>| c.as_ref().is_some_and(|c| Rc::ptr_eq(c, client));
    for handle in handles {
        handle.0.update(cx, |ui, cx| {
            if ui.ctx.as_ref().is_some_and(|ctx| holds(&ctx.client)) {
                ui.ctx = None;
                if let Some(channel) = ui.pins.take() {
                    client.messages().close_pins(channel);
                }
                ui.pins_error.clear();
                ui.deleting = None;
                ui.deleting_busy = false;
                ui.menu = None;
            }
            if ui.moderating.as_ref().is_some_and(|m| holds(&m.client)) {
                ui.moderating = None;
            }
            ui.earlier.retain(|m| !holds(&m.client));
            if ui.reporting.as_ref().is_some_and(|r| holds(&r.client)) {
                ui.reporting = None;
            }
            ui.editing.retain(|_, e| !holds(&e.client));
            // The selection names rows of what is let go.
            ui.selection = None;
            ui.shift_from = None;
            cx.notify();
        });
    }
}

/// The state of `window`'s log that a closure of an action reaches (`None` before its timeline's first frame).
pub fn handle(window: &Window, cx: &App) -> Option<Entity<MessageUi>> {
    crate::per_window::get::<UiHandle>(window.window_handle().window_id(), cx).map(|h| h.0.clone())
}

impl MessageUi {
    /// When what held the focus goes away with its conversation (a menu, a row), the log mounted in its place takes it: with
    /// the focus nowhere, the shell's keys would do nothing. Made once.
    pub(crate) fn keep_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_in
            .push(cx.on_focus_lost(window, |u, window, cx| {
                if let Some(log) = u.log_focus.as_ref().filter(|_| u.mounting) {
                    window.focus(log, cx);
                }
            }));
    }

    /// Writer (a) of a surface's latch (`field`): focus arriving in `focus` by keyboard (Tab from the composer, a
    /// keyboard jump) turns it on, by anything else off. Made once per surface.
    pub(crate) fn latch_on_focus_in(
        &mut self,
        focus: &gpui::FocusHandle,
        field: fn(&mut MessageUi) -> &mut bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_in
            .push(cx.on_focus_in(focus, window, move |u, window, cx| {
                let keyboard = window.last_input_was_keyboard();
                // The row's draw read the latch before this focus-in wrote it: draw again.
                if std::mem::replace(field(u), keyboard) != keyboard {
                    // Focus listeners run inside the draw, which ends by clearing any refresh asked for in it.
                    window.defer(cx, |window, _| window.refresh());
                }
            }));
    }

    /// Decision D7: a selection with an endpoint in row `key` (being edited or deleted) is cleared.
    pub fn drop_selection_at(&mut self, key: &str) {
        if self
            .selection
            .as_ref()
            .is_some_and(|s| s.anchor.key == key || s.head.key == key)
        {
            self.selection = None;
        }
    }

    /// The channel's log is not on screen (a stage took its place): it mounts anew when it comes back (see
    /// [`LogEntrances::unmount`]), and its selection and its rows' geometry go (Ruling R12).
    pub fn unmount_log(&mut self) {
        self.log.unmount();
        self.opened = None;
        if self
            .selection
            .as_ref()
            .is_some_and(|s| s.pane == super::selection::Pane::Log)
        {
            self.selection = None;
        }
        self.geometry.borrow_mut().begin_frame();
    }

    /// Whether the row `key` is the flashing one (a jump to it that has not run its course).
    pub fn flashing(&self, key: &str) -> bool {
        self.flash
            .as_ref()
            .is_some_and(|(k, at)| k == key && at.is_none_or(|at| at.elapsed() < FLASH))
    }

    /// The row `key` being drawn: which jump's flash it shows (`flash_seq`), if it is the flashing row and the flash is not
    /// over. The flash starts at the row's first draw; one redraw at its end takes the tint off (reduced motion has no
    /// frames of its own).
    pub fn flash_of(&mut self, key: &str, cx: &mut Context<Self>) -> Option<u64> {
        let (_, at) = self.flash.as_mut().filter(|(k, _)| k == key)?;
        if at.is_none() {
            *at = Some(Instant::now());
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(FLASH).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        at.is_some_and(|at| at.elapsed() < FLASH)
            .then_some(self.flash_seq)
    }

    /// The channel's log is drawn at `now` for `key` (the channel and whether its timeline is read: a change of either mounts
    /// the log anew, as Conversation.tsx's `key={logKey}` does) with the rows `order`; see [`LogEntrances::enter`].
    pub fn enter_log(
        &mut self,
        key: (ChannelId, bool),
        order: &[String],
        now: Instant,
        reduced: bool,
    ) -> LogMotion {
        self.log.enter(key, order, now, reduced)
    }

    /// Starts editing `item`: the field holds the text as `@names`, focused with the caret at its end. One that is being
    /// edited already keeps what was typed, and opens afresh when nothing was. Other editors stay open, unless nothing was
    /// changed in them.
    pub fn begin_edit(
        &mut self,
        ctx: &SlotCx,
        item: &TimelineItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Only the viewer's own message, from any of their devices, can be edited: the core sends no edit of another
        // person's and every receiver ignores one (the instance cannot read an edit), so a foreign row never shows an
        // editor.
        let mine = item.mine(ctx.state.account.user_id);
        if !mine {
            return;
        }
        let (Some(channel), Some(msg)) = (ctx.channel, item.msg_id) else {
            return;
        };
        // An edit is a send into the conversation (a type-1 fold through the core's `send_prepare`): while the trust gate
        // holds it, as it pauses the composer, no editor opens.
        if super::composing::trust_block(&ctx.state, channel).is_some() {
            return;
        }
        self.editing
            .retain(|key, e| *key == item.key || e.changed(cx));
        self.menu = None;
        if !self.editing.get(&item.key).is_some_and(|e| e.changed(cx)) {
            self.open_editor(ctx, item, (channel, msg), window, cx);
        }
        let input = &self.editing[&item.key].input;
        window.focus(&input.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    /// The row `item` is drawn: its editor follows a change of the message from another device, and closes with a deleted
    /// message, as long as the person changed nothing in it. What they typed stays, but is not saved to a deleted message.
    pub fn settle_edit(
        &mut self,
        ctx: &SlotCx,
        item: &TimelineItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(e) = self.editing.get_mut(&item.key) else {
            return;
        };
        let changed = e.changed(cx);
        let at = (e.channel, e.msg);
        if item.state == TimelineItemState::Deleted {
            e.gone = true;
            if !changed {
                self.editing.remove(&item.key);
            }
        } else if !changed && e.body != item.body {
            self.open_editor(ctx, item, at, window, cx);
        }
    }

    /// Opens the editor of the own message `item` at `at` with the text as it is now; one that is open keeps its field.
    fn open_editor(
        &mut self,
        ctx: &SlotCx,
        item: &TimelineItem,
        (channel, msg): (ChannelId, MessageId),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let client = ctx.client.clone();
        let state = &ctx.state;
        let community = state.channel(channel).map(|c| c.community_id);
        let members = community
            .and_then(|c| state.members.get(&c))
            .map(Vec::as_slice)
            .unwrap_or_default();
        // Conversation.tsx: an edit is encoded with the composer's rule (the channel's bits, the shell's rule while
        // unknown) and with the offered roles plus every role the message already names (`editRoles`).
        let (_, all_roles) = crate::screens::composer::mention_rights(state, Some(channel));
        let self_user = state.account.user_id.map(|u| u.hex());
        let (text, emoji) = editable_text_with_emoji(
            &item.body,
            members,
            self_user
                .as_deref()
                .map(|id| (id, state.account.username.as_str())),
            &all_roles,
            &|id| {
                dilla_client::features::notify::visible_channel_name(
                    state,
                    state.channel(channel).map(|c| c.community_id),
                    id,
                )
            },
        );
        let usernames: Vec<&str> = members.iter().map(|m| m.username.as_str()).collect();
        let (broadcast, roles) = edit_rights(state, channel, &item.body, &usernames);
        let mut picks = super::shortcodes::EmojiPicks::default();
        picks.sync(&text);
        for (at, name, id) in emoji {
            let end = at + name.chars().count() + 2;
            picks.bind(&name, &name, id, (at, end));
        }
        let input = match self.editing.remove(&item.key) {
            Some(e) => e.input,
            None => cx.new(|cx| TextareaState::new(window, cx).submit_on_enter(true)),
        };
        input.update(cx, |s, cx| s.set_value(text.clone(), window, cx));
        let sub = cx.subscribe_in(&input, window, Self::on_edit_event);
        // Ruling R12: the row's body becomes the editor, so a selection ending in it goes (Decision D7).
        self.drop_selection_at(&item.key);
        let editing = Editing {
            key: item.key.clone(),
            channel,
            msg,
            mine: true,
            input,
            opened: text,
            gone: false,
            client,
            window: window.window_handle().window_id(),
            members: members
                .iter()
                .filter(|m| !m.username.is_empty())
                .map(|m| MentionMember {
                    user_id: m.user_id.hex(),
                    username: m.username.clone(),
                })
                .collect(),
            usernames: usernames.iter().map(|u| (*u).to_owned()).collect(),
            body: item.body.clone(),
            roles,
            broadcast,
            picks,
            _subscription: sub,
        };
        self.editing.insert(item.key.clone(), editing);
    }

    fn on_edit_event(
        &mut self,
        input: &Entity<TextareaState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                // The edit moves or drops the emoji it passed or touched.
                let value = input.read(cx).value().to_string();
                if let Some(e) = self.editing.values_mut().find(|e| e.input == *input) {
                    e.picks.changed(&value);
                }
                cx.notify()
            }
            InputEvent::PressEnter { shift: false, .. } => {
                // Enter during an IME composition confirms it and never saves (the web's `isComposing`).
                let composing = input
                    .update(cx, |s, cx| s.marked_text_range(window, cx))
                    .is_some();
                let edited = self.editing.values().find(|e| e.input == *input);
                if let Some(key) = edited.map(|e| e.key.clone()).filter(|_| !composing) {
                    self.save_edit(&key, cx);
                }
            }
            _ => {}
        }
    }

    /// Whether the edit of the row `key` may be saved: not blank, not over the budget, not of a deleted message, and not
    /// into a conversation the trust gate holds (the state the log was last drawn with: the gate may have closed since the
    /// editor opened).
    pub fn can_save(&self, key: &str, cx: &App) -> bool {
        self.editing.get(key).is_some_and(|e| {
            !e.gone
                && !e.input.read(cx).value().trim().is_empty()
                && e.used(cx) <= EDIT_MAX
                && !self
                    .ctx
                    .as_ref()
                    .is_some_and(|c| super::composing::trust_block(&c.state, e.channel).is_some())
        })
    }

    /// Saves the edit of the row `key`: the fold is queued and the editor closes (the row changes when the core folds it).
    pub fn save_edit(&mut self, key: &str, cx: &mut Context<Self>) {
        // Own messages only (begin_edit refuses the rest; checked again here against the timeline the editor was opened on).
        if !self.can_save(key, cx) || !self.editing.get(key).is_some_and(|e| e.mine) {
            return;
        }
        let Some(e) = self.editing.remove(key) else {
            return;
        };
        let text = e.encoded(cx);
        if let Some(client) = &e.client {
            let done = client.messages().edit(e.channel, e.msg, text);
            let shown_in = Some(e.window);
            // A refused save is said, never dropped: the changed-key copy for the trust gate, else the code.
            cx.spawn(async move |_, cx| {
                let Some(text) = edit_refusal(done.await) else {
                    return;
                };
                cx.update(|cx| {
                    dilla_desktop_ui::components::toast::show_error_toast_in(shown_in, text, cx);
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// Escape: the editor of the row `key` closes and nothing changes.
    pub fn cancel_edit(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.editing.remove(key).is_some() {
            cx.notify();
        }
    }

    /// The delete dialog asks about `msg`. Ignored while a delete is in flight (review I4): its answer closes the dialog
    /// it was asked in, so a new question would be closed by it, and a second request could go out.
    pub fn ask_delete(&mut self, channel: ChannelId, msg: MessageId, cx: &mut Context<Self>) {
        if self.deleting_busy {
            return;
        }
        self.menu = None;
        // Ruling R12: a selection ending in the row asked about goes (Decision D7).
        let key = self
            .ctx
            .as_ref()
            .and_then(|c| c.state.timelines.get(&channel))
            .and_then(|t| t.items.iter().find(|i| i.msg_id == Some(msg)))
            .map(|i| i.key.clone());
        if let Some(key) = key {
            self.drop_selection_at(&key);
        }
        self.deleting = Some(Deleting { channel, msg });
        self.deleting_busy = false;
        cx.notify();
    }

    pub fn cancel_delete(&mut self, cx: &mut Context<Self>) {
        self.deleting = None;
        self.deleting_busy = false;
        cx.notify();
    }

    /// The dialog opens on `item` with an empty reason and the start of the message's text. `back` is the message's row. Nothing happens while another removal is being sent.
    pub fn ask_moderate(
        &mut self,
        ctx: &SlotCx,
        item: &TimelineItem,
        back: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let files = if item.attachments.is_empty() {
            FilesOf::None
        } else if ctx.state.reports.features.file_removals() {
            FilesOf::GoToo
        } else {
            FilesOf::Stay
        };
        self.ask_removal(ctx, item, RemovalSubject::Message(files), back, window, cx);
    }

    /// The same for the file `index` of `item`. The focus comes back to `button`, the file's own, or to the message's `row`
    /// once the file is gone.
    pub fn ask_remove_file(
        &mut self,
        ctx: &SlotCx,
        item: &TimelineItem,
        index: u32,
        (row, button): (Option<FocusHandle>, FocusHandle),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use dilla_client::features::attachments::safe_name;
        let Some(file) = item.attachments.iter().find(|a| a.index == index) else {
            return;
        };
        let place = (ctx.channel).and_then(|c| Some(ctx.state.channel(c)?.community_id));
        let members = crate::screens::timeline::author_book_in(&ctx.state, place);
        let author = crate::screens::timeline::author(&ctx.state, &members, place, item);
        let name = safe_name(&file.name, t("shell.attachment.unnamed"));
        let subject = RemovalSubject::File(FileSubject {
            index,
            name: Zeroizing::new(super::report::plain(&name)),
            size: crate::screens::attachments::ui::format_size(file.size),
            author: super::report::plain(&author),
            button,
        });
        self.ask_removal(ctx, item, subject, row, window, cx);
    }

    fn ask_removal(
        &mut self,
        ctx: &SlotCx,
        item: &TimelineItem,
        subject: RemovalSubject,
        back: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(channel), Some(msg), Some(seq)) = (ctx.channel, item.msg_id, item.seq) else {
            return;
        };
        let Some(at) = ctx.state.channel(channel) else {
            return;
        };
        if (self.moderating.as_ref()).is_some_and(|m| m.phase == ModPhase::Sending) {
            return;
        }
        let community = at.community_id;
        let (body, excerpt) = match subject {
            RemovalSubject::Message(_) => (
                Zeroizing::new(item.body.clone()),
                Some(excerpt_of(&ctx.state, channel, item)),
            ),
            RemovalSubject::File(_) => (Zeroizing::default(), None),
        };
        let reason = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder(t("shell.moderation.reason.placeholder"))
        });
        let typed = |ui: &mut Self,
                     input: &Entity<TextareaState>,
                     event: &InputEvent,
                     window: &mut Window,
                     cx: &mut Context<Self>| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            let Some(m) = ui.moderating.as_mut().filter(|m| m.reason == *input) else {
                return;
            };
            if !m.stays() {
                m.refused = None;
            }
            // Read out as it comes, when there is none left, and why Remove went off; not at each letter between.
            let room = Room::of(&m.reason_text(cx));
            let before = std::mem::replace(&mut m.room, room);
            if room != Room::Enough
                && std::mem::discriminant(&room) != std::mem::discriminant(&before)
            {
                let said = match room {
                    Room::Over => super::removal::blocked_why(m, cx)
                        .map_or_else(|| room.said(), str::to_owned),
                    room => room.said(),
                };
                dilla_desktop_ui::a11y::announce(said, window, cx);
            }
            cx.notify();
        };
        let typed = cx.subscribe_in(&reason, window, typed);
        self.menu = None;
        self.file_menu = None;
        self.set_aside();
        let members = crate::screens::timeline::author_book_in(&ctx.state, Some(community));
        let author = crate::screens::timeline::author(&ctx.state, &members, Some(community), item);
        let clock = ctx.clock;
        let time = crate::format::time_in(item.ts, &|secs| clock.offset(secs));
        self.moderating = Some(Moderating {
            channel,
            community,
            msg,
            seq,
            place: super::report::plain(&format!("#{}", at.name)),
            subject,
            author: super::report::plain(&author),
            time,
            body,
            excerpt,
            edited: Edited::No,
            sent_reason: Zeroizing::new(String::new()),
            #[cfg(test)]
            sent_logged: None,
            logged: LogSaid::default(),
            kept: None,
            reason,
            phase: ModPhase::Confirm,
            removal: None,
            proof: None,
            evidence: None,
            doubt: false,
            refused: None,
            open: true,
            client: ctx.client.clone(),
            back,
            text: cx.focus_handle().tab_stop(true),
            note: cx.focus_handle(),
            cancel: cx.focus_handle().tab_stop(true),
            act: cx.focus_handle().tab_stop(true),
            room: Room::Enough,
            _typed: typed,
        });
        cx.notify();
    }

    /// Conversation.tsx `closeModerateDialog`: the dialog closes; what is still unsettled stays as the status line, and a
    /// reason on its way says nothing until it did not get there.
    /// The row gets its focus back. Nothing closes while the removal is being sent.
    pub fn close_moderate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.moderating.as_mut() else {
            return;
        };
        if m.phase == ModPhase::Sending {
            return;
        }
        if let Some(back) = m.back().filter(|_| m.open) {
            back.focus(window, cx);
        }
        m.open = false;
        let told = m.kept.take();
        if matches!(m.phase, ModPhase::Confirm | ModPhase::Gone) || m.settled() {
            self.moderating = None;
        }
        if let Some(told) = told {
            self.told_of_files([told], cx);
        }
        cx.notify();
    }

    /// Another removal takes the place of the present one, whose end the person was not told, or can still act on.
    fn set_aside(&mut self) {
        let untold = |m: &Moderating| m.phase == ModPhase::Result && (!m.open || !m.settled());
        if let Some(mut m) = self.moderating.take().filter(untold) {
            m.open = false;
            // Only its line under the log is left of it.
            (m.body, m.excerpt) = (Zeroizing::new(String::new()), None);
            self.earlier.push(m);
        }
    }

    /// The removal `of`, whose line under the log was pressed, is the present one.
    pub(super) fn take_up(&mut self, of: EntityId) {
        if let Some(at) = self.earlier.iter().position(|m| m.id() == of) {
            let m = self.earlier.remove(at);
            self.set_aside();
            self.moderating = Some(m);
        }
    }

    /// The person has done with the removal `of`, whose dialog is closed. The button they pressed goes with it, so its
    /// message's row has the focus; in the box of reasons the next row there ([`super::removal::ReasonsBox`]).
    pub(super) fn put_away(&mut self, of: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        self.take_up(of);
        let Some(mut m) = self.moderating.take_if(|m| m.id() == of) else {
            return;
        };
        if let Some(row) = m.back().filter(|_| !m.reason_missing()) {
            row.focus(window, cx);
        }
        self.told_of_files(m.kept.take(), cx);
        cx.notify();
    }

    /// The person was told of `kept`: neither the dialog nor the line under the log says it again.
    pub(super) fn told_of_files(
        &mut self,
        kept: impl IntoIterator<Item = KeptFiles>,
        cx: &mut Context<Self>,
    ) {
        let client = self.ctx.as_ref().and_then(|ctx| ctx.client.clone());
        for k in kept {
            self.told_of_files.push(k);
            if let Some(client) = &client {
                client.moderation().told_of_files(k.channel, k.seq);
            }
        }
        cx.notify();
    }

    /// The files that stay of the messages removed in `channel`, for the reasons that were not told yet; except of one
    /// whose dialog says it itself.
    pub(super) fn files_kept(&self, state: &AppState, channel: ChannelId) -> Vec<KeptFiles> {
        let asked = |k: &KeptFiles| {
            let m = (self.moderating.as_ref()).filter(|m| m.open && m.file().is_none());
            m.is_some_and(|m| (m.channel, m.seq) == (k.channel, k.seq))
        };
        let untold = |mut k: KeptFiles| {
            let told = self.told_of_files.iter();
            for t in told.filter(|t| (t.channel, t.seq) == (k.channel, k.seq)) {
                k.shown_elsewhere &= !t.shown_elsewhere;
                k.anothers &= !t.anothers;
            }
            (k.shown_elsewhere || k.anothers).then_some(k)
        };
        let kept = state.messages.files_kept.iter().copied();
        kept.filter(|k| k.channel == channel && !asked(k))
            .filter_map(untold)
            .collect()
    }

    /// What the message left on the host whose end the dialog shows, as the state says now.
    fn kept_now(&self) -> Option<KeptFiles> {
        let m = (self.moderating.as_ref())
            .filter(|m| m.open && m.phase == ModPhase::Result && m.file().is_none())?;
        let ctx = self.ctx.as_ref()?;
        let mut kept = ctx.state.messages.files_kept.iter();
        kept.find(|k| (k.channel, k.seq) == (m.channel, m.seq))
            .copied()
    }

    fn kept_changed(&self) -> bool {
        let m = self.moderating.as_ref().filter(|m| m.open);
        m.is_some_and(|m| m.kept != self.kept_now())
    }

    fn note_kept(&mut self, cx: &mut Context<Self>) {
        let kept = self.kept_now();
        if let Some(m) = self
            .moderating
            .as_mut()
            .filter(|m| m.open && m.kept != kept)
        {
            m.kept = kept;
            cx.notify();
        }
    }

    /// Conversation.tsx `removeForEveryone`: sends the removal with the typed reason. A refused removal goes back to the
    /// reason and says why; a failure goes back to it too and is shown (the shell's command error).
    pub fn remove_for_everyone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.moderating.as_mut() else {
            return;
        };
        let reason = m.reason_text(cx);
        if m.phase != ModPhase::Confirm || !m.can_remove(cx) {
            return;
        }
        m.refused = None;
        m.edited = Edited::No;
        m.sent_reason = reason.clone();
        let logged = m.logged.logged();
        let (channel, msg, seq, shown) = (m.channel, m.msg, m.seq, m.body.clone());
        let file = m.file().map(|f| f.index);
        #[cfg(test)]
        {
            m.sent_logged = Some(logged);
        }
        let Some(client) = m.client.clone() else {
            // A fixture: nothing is sent.
            #[cfg(feature = "automation")]
            if let Some(end) = TEST_END.get() {
                m.wait(window, cx);
                let of = m.id();
                let end = match end {
                    TestEnd::InTurn(odd, even) => {
                        TestEnd::Answered(if m.seq % 2 == 1 { odd } else { even })
                    }
                    end => end,
                };
                match end {
                    TestEnd::InTurn(..) => {}
                    TestEnd::Accepted => self.removal_accepted(of, [7; 16], window, cx),
                    TestEnd::Answered(end) => {
                        if end.removal == Removal::Rejected(Refusal::Changed) {
                            // As if it had been another text that was asked about.
                            m.body = Zeroizing::new(String::new());
                        }
                        self.removal_answered(end, window, cx);
                    }
                }
            }
            cx.notify();
            return;
        };
        let of = m.id();
        let moderation = Self::telling(client.moderation(), of, window, cx);
        // The removal opts in to the unsent deadline: a socket that cannot take it fails it `E_NETWORK` after 15 s.
        let job = dilla_client::waited(|| {
            moderation.run(move |mo| async move {
                match file {
                    None => {
                        mo.remove_shown(channel, msg, seq, shown, &reason, logged)
                            .await
                    }
                    Some(index) => {
                        mo.remove_file(channel, msg, (seq, index), &reason, logged)
                            .await
                    }
                }
            })
        });
        let Some(m) = self.moderating.as_mut() else {
            return;
        };
        m.wait(window, cx);
        let shown_in = Some(window.window_handle().window_id());
        cx.spawn_in(window, async move |this, cx| {
            let answer = job.await;
            let _ = this.update_in(cx, |ui, window, cx| {
                if ui.earlier_answered(of, answer.as_ref().ok(), cx) {
                    return;
                }
                let Some(m) = ui.moderating.as_mut().filter(|m| m.id() == of) else {
                    return;
                };
                match answer {
                    Ok(outcome) => ui.removal_answered(outcome, window, cx),
                    // It is removed: only the reason can have failed.
                    Err(_) if m.removal == Some(Removal::Accepted) => {
                        m.hears(Evidence::Unknown);
                    }
                    Err(e) => {
                        m.phase = ModPhase::Confirm;
                        match m.logged.logged() {
                            true => m.reason.read(cx).focus_handle(cx).focus(window, cx),
                            false => m.cancel.focus(window, cx),
                        }
                        let text = super::actions::too_many_removals(&e.code)
                            .map_or_else(|| super::actions::failure_text(&e.code), str::to_owned);
                        dilla_desktop_ui::components::toast::show_error_toast_in(
                            shown_in, text, cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// `moderation`, which tells the dialog `of` that its message or file is removed, before its reason is dealt with.
    fn telling(
        moderation: dilla_client::features::moderation::Moderation,
        of: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> dilla_client::features::moderation::Moderation {
        let (tx, rx) = tokio::sync::oneshot::channel();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(proof) = rx.await else {
                return;
            };
            let _ = this.update_in(cx, |ui, window, cx| {
                ui.removal_accepted(of, proof, window, cx);
            });
        })
        .detach();
        let tx = std::sync::Mutex::new(Some(tx));
        moderation.telling(move |proof| {
            let tx = tx.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(tx) = tx {
                let _ = tx.send(proof);
            }
        })
    }

    /// The server took the removal of the dialog `of`. Its reason is on its way still.
    pub(super) fn removal_accepted(
        &mut self,
        of: EntityId,
        proof: [u8; 16],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let waits = |m: &&mut Moderating| m.id() == of && m.phase == ModPhase::Sending;
        let Some(m) = self.moderating.as_mut().filter(waits) else {
            return;
        };
        m.phase = ModPhase::Result;
        m.removal = Some(Removal::Accepted);
        m.proof = Some(proof);
        m.evidence = None;
        m.act.focus(window, cx);
        self.note_the_end(cx);
        cx.notify();
    }

    /// The answer of the removal `of` when another one took its place; whether that is so.
    pub(super) fn earlier_answered(
        &mut self,
        of: EntityId,
        outcome: Option<&RemovalOutcome>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(m) = self.earlier.iter_mut().find(|m| m.id() == of) else {
            return false;
        };
        match outcome {
            Some(outcome) => m.take(*outcome),
            None => m.hears(Evidence::Unknown),
        }
        self.end_earlier();
        cx.notify();
        true
    }

    /// What became of the reasons of [`Self::earlier`]; one that is in the log needs no word.
    fn end_earlier(&mut self) -> bool {
        let mut ended = false;
        let reasons = self.ctx.as_ref().map(|ctx| &ctx.state.messages.reasons);
        self.earlier.retain_mut(|m| {
            if let Some(evidence) = reasons.and_then(|r| m.ended(r)) {
                m.hears(evidence);
                ended = true;
            }
            m.evidence != Some(Evidence::Accepted)
        });
        ended
    }

    /// The reason of a dialog that was closed while it was on its way is in the log: nobody has to hear of it.
    fn drop_told(&mut self, was_under_way: bool) {
        let done = |m: &Moderating| !m.open && m.evidence == Some(Evidence::Accepted);
        if was_under_way && self.moderating.as_ref().is_some_and(done) {
            self.moderating = None;
        }
    }

    /// The dialog's answer. Most often an edit that it names is in the log by now, and "wait for it" is never said.
    pub(super) fn removal_answered(
        &mut self,
        outcome: RemovalOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(m) = self.moderating.as_mut() {
            let was_under_way = m.under_way();
            m.answered(outcome, window, cx);
            self.reread_removal(window, cx);
            self.note_the_end(cx);
            self.drop_told(was_under_way);
        }
    }

    /// For the sentence that is drawn now: whether the moderation log keeps the reason.
    pub(super) fn say_of_the_log(&mut self) -> bool {
        match (&self.ctx, &mut self.moderating) {
            (Some(ctx), Some(m)) if m.phase == ModPhase::Confirm => {
                m.logged.say(&ctx.state.bot, m.community)
            }
            _ => false,
        }
    }

    /// What became of the reason that the open dialog still says is on its way.
    fn reason_ended(&self) -> Option<Evidence> {
        let reasons = &self.ctx.as_ref()?.state.messages.reasons;
        self.moderating.as_ref()?.ended(reasons)
    }

    pub(super) fn news_of_the_end(&self) -> bool {
        let reasons = self.ctx.as_ref().map(|ctx| &ctx.state.messages.reasons);
        let earlier = |m: &Moderating| reasons.is_some_and(|r| m.ended(r).is_some());
        self.kept_changed() || self.reason_ended().is_some() || self.earlier.iter().any(earlier)
    }

    pub(super) fn note_the_end(&mut self, cx: &mut Context<Self>) {
        let ended = self.reason_ended();
        if let (Some(evidence), Some(m)) = (ended, self.moderating.as_mut()) {
            let was_under_way = m.under_way();
            m.hears(evidence);
            self.drop_told(was_under_way);
            cx.notify();
        }
        if self.end_earlier() {
            cx.notify();
        }
        self.note_kept(cx);
    }

    pub(super) fn removal_asks(&self) -> bool {
        let asks = |m: &Moderating| m.open && m.phase == ModPhase::Confirm;
        self.moderating.as_ref().is_some_and(asks)
    }

    /// While the dialog asks: a message that was removed leaves it at once. After a press that found the message edited, it
    /// shows how that reads now, once the timeline does; an edit that no press found waits for one.
    pub(super) fn reread_removal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.removal_asks() {
            return;
        }
        let (Some(state), Some(m)) = (self.latest(), self.moderating.as_mut()) else {
            return;
        };
        let now = match m.file().map(|f| f.index) {
            Some(index) => anew::file_gone(&state, m.channel, m.msg, index).then_some(Now::Gone),
            None => anew::now(&state, m.channel, m.msg, &m.body),
        };
        match now {
            Some(Now::Gone) => {
                m.gone();
                m.act.focus(window, cx);
            }
            Some(Now::Reads(item)) if m.edited == Edited::Waiting => {
                m.body = Zeroizing::new(item.body.clone());
                m.excerpt = Some(excerpt_of(&state, m.channel, item));
                m.edited = Edited::Shown;
                // Not from somebody who went back to the reason meanwhile.
                if m.cancel.is_focused(window) {
                    m.note.focus(window, cx);
                }
            }
            _ => return,
        }
        cx.notify();
    }

    /// Conversation.tsx `retryModerationEvidence`: an unknown removal is checked or posted again with the same proof; an
    /// accepted one has its evidence sent again. The dialog opens again for it.
    pub fn retry_moderation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.moderating.as_mut() else {
            return;
        };
        let (Some(proof), Some(client)) = (m.proof, m.client.clone()) else {
            return;
        };
        if m.phase == ModPhase::Sending || m.under_way() {
            return;
        }
        m.open = true;
        if m.removal == Some(Removal::Accepted) {
            m.evidence = None;
            m.act.focus(window, cx);
        } else {
            m.wait(window, cx);
        }
        let of = m.id();
        // Of a file, that asks for its reason too.
        let resolves = m.removal == Some(Removal::Unknown) || m.file().is_some();
        let (community, reason) = (
            m.community,
            m.logged.logged().then(|| m.sent_reason.clone()),
        );
        let moderation = Self::telling(client.moderation(), of, window, cx);
        // The retry (and its evidence, the dialog's own sealed request) opts in to the unsent deadline too.
        let job = dilla_client::waited(|| {
            moderation.run(move |mo| async move {
                if resolves {
                    // manual-removal.ts `resolveManualRemoval`: any failure is an unknown outcome.
                    Ok(mo.resolve_removal(proof).await.unwrap_or(RemovalOutcome {
                        removal: Removal::Unknown,
                        proof_request_id: proof,
                        evidence_request_id: None,
                        evidence: Evidence::Unknown,
                    }))
                } else {
                    let reason = reason.as_ref().map(|r| r.as_str());
                    let (request, evidence) =
                        mo.send_removal_evidence(community, proof, reason).await;
                    Ok(RemovalOutcome {
                        removal: Removal::Accepted,
                        proof_request_id: proof,
                        evidence_request_id: Some(request),
                        evidence,
                    })
                }
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = job.await;
            let _ = this.update_in(cx, |ui, window, cx| {
                if ui.earlier_answered(of, answer.as_ref().ok(), cx) {
                    return;
                }
                let Some(m) = ui.moderating.as_mut().filter(|m| m.id() == of) else {
                    return;
                };
                match answer {
                    Ok(outcome) => ui.removal_answered(outcome, window, cx),
                    Err(_) => {
                        m.phase = ModPhase::Result;
                        m.hears(Evidence::Unknown);
                        if m.open {
                            m.act.focus(window, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn set_menu(&mut self, key: Option<String>, cx: &mut Context<Self>) {
        if self.menu != key {
            self.menu = key;
            cx.notify();
        }
    }

    pub fn open_pins(&mut self, channel: ChannelId, cx: &mut Context<Self>) {
        self.pins = Some(channel);
        self.pins_error.remove(&channel);
        self.bump_pins(channel);
        cx.notify();
    }

    /// Starts a new read generation of `channel`'s pins; answers its token.
    fn bump_pins(&mut self, channel: ChannelId) -> u64 {
        let t = self.pins_token.entry(channel).or_insert(0);
        *t += 1;
        *t
    }

    /// The token of the pins read now current for `channel`.
    pub fn pins_token_of(&self, channel: ChannelId) -> u64 {
        self.pins_token.get(&channel).copied().unwrap_or(0)
    }

    /// A pins read of generation `token` answered. Every failure is logged, by its code only. It is recorded only while
    /// that channel's dialog is open and `token` is still the current read: a late answer of an earlier read, or one that
    /// outlived its dialog, leaves nothing in the dialog. Success, and a read parked for a group that cannot be read yet
    /// (which answers Ok), record nothing. Answers whether the view must be drawn again.
    pub fn pins_read_answered<E>(
        &mut self,
        channel: ChannelId,
        token: u64,
        answer: &Result<Result<(), dilla_client::ClientError>, E>,
    ) -> bool {
        if super::actions::failure_code(answer).is_none() {
            return false;
        }
        // The code-only form: a `Sync` string is passed through verbatim by `failure_code`.
        let log_code = match answer {
            Ok(Err(e)) => e.code(),
            _ => "stopped",
        };
        log::warn!("pins read failed: {log_code}");
        self.pins == Some(channel)
            && self.pins_token_of(channel) == token
            && self.pins_error.insert(channel)
    }

    /// The pins dialog's Retry: forgets the failure, starts a new read generation and calls `read` with its token. With
    /// no failure recorded (a second press before the redraw, a closed dialog) it does nothing.
    pub fn retry_pins(&mut self, channel: ChannelId, read: impl FnOnce(u64)) {
        if self.pins == Some(channel) && self.pins_error.remove(&channel) {
            let token = self.bump_pins(channel);
            read(token);
        }
    }

    pub fn close_pins(&mut self, cx: &mut Context<Self>) {
        // The client forgets a read waiting for a gate release, and the pins it published.
        if let (Some(channel), Some(client)) = (
            self.pins,
            self.ctx.as_ref().and_then(|ctx| ctx.client.as_ref()),
        ) {
            client.messages().close_pins(channel);
        }
        if let Some(channel) = self.pins {
            self.pins_error.remove(&channel);
            self.bump_pins(channel);
        }
        self.pins = None;
        self.unpinning = None;
        cx.notify();
    }

    /// The notice `channel`'s conversation shows (`strings.rs` key), if any.
    pub fn notice_in(&self, channel: ChannelId) -> Option<&'static str> {
        self.notice.filter(|(c, _)| *c == channel).map(|(_, k)| k)
    }

    /// Conversation.tsx's jump effect: the message a jump aims at is not in `channel`'s loaded log, so the conversation
    /// says the original is further back (`shell.message.replyNotLoaded`) instead of jumping.
    pub fn not_loaded(&mut self, channel: ChannelId, cx: &mut Context<Self>) {
        self.notice = Some((channel, "shell.message.replyNotLoaded"));
        cx.notify();
    }

    /// The same for the message of a case in the moderation log, which may also be in a thread, or gone.
    pub fn case_not_found(&mut self, channel: ChannelId, cx: &mut Context<Self>) {
        self.notice = Some((channel, "shell.message.caseNotFound"));
        cx.notify();
    }

    /// The notice's Dismiss.
    pub fn dismiss_notice(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        cx.notify();
    }

    /// Closes the menu of a link, and forgets its address.
    pub(crate) fn close_link_menu(&mut self) {
        self.links.close_menu();
    }

    /// A jump to `key`: the log scrolls it into view and the row flashes the accent tint for 1.4 s.
    pub fn jump_to(&mut self, key: String, cx: &mut Context<Self>) {
        self.flash = Some((key.clone(), None));
        self.flash_seq += 1;
        self.jump = Some(key);
        cx.notify();
    }

    /// "Jump to first unread" (the pill, Shift+PageUp): the log scrolls to the row the "new messages" divider sits above and
    /// the row flashes ([`MessageUi::jump_to`]). While that row is not loaded the log's page grows ("load earlier") until it
    /// is, or nothing is left. A log that holds no unread row does nothing.
    pub fn jump_to_first_unread(&mut self, window: gpui::WindowId, cx: &mut Context<Self>) {
        let Some((state, client, channel)) = self
            .ctx
            .as_ref()
            .and_then(|c| Some((c.state.clone(), c.client.clone(), c.channel?)))
        else {
            return;
        };
        let Some(client) = client else {
            // A fixture has no client to read more from: the rows it holds are all there is.
            if let Look::Found(key) = look_for_unread(&state, channel) {
                self.jump_to(key, cx);
            }
            return;
        };
        cx.spawn(async move |this, cx| {
            let held = |client: &Client| {
                client
                    .state()
                    .borrow()
                    .timelines
                    .get(&channel)
                    .map(|t| t.items.len())
            };
            let found = reach_first_unread(
                || look_for_unread(&client.state().borrow(), channel),
                || {
                    let before = held(&client);
                    let answer = client.load_earlier(channel);
                    let client = &client;
                    async move {
                        // A failed load says why; one that publishes nothing longer ends the search quietly.
                        match super::actions::failure_code(&answer.await) {
                            Some(code) => Err(code),
                            None => Ok(held(client) > before),
                        }
                    }
                },
            )
            .await;
            // Nothing unread, or nothing more to read, is no failure: only a found row or an error does anything.
            match found {
                Ok(Some(key)) => {
                    let _ = this.update(cx, |this, cx| this.jump_to(key, cx));
                }
                Err(code) => {
                    cx.update(|cx| super::actions::report_failure(window, Some(code), cx));
                }
                Ok(None) => (),
            }
        })
        .detach();
    }

    /// A search hit's row (Shell.tsx:1788-1793): it becomes the log's active row, and the log scrolls it to the middle of
    /// the viewport and gives it the focus on its next frame. The row does not flash.
    pub fn focus_row(&mut self, key: String, cx: &mut Context<Self>) {
        self.active = Some(key.clone());
        self.jump = Some(key);
        self.centre = true;
        cx.notify();
    }
}

/// What a look at `channel`'s loaded rows finds for "jump to first unread".
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Look {
    /// The key of the first unread row.
    Found(String),
    /// Every loaded row is after the read marker and there are earlier ones: the first unread is further back.
    Earlier,
    /// Nothing is unread (or the log holds no marker).
    Nothing,
}

/// The first unread row of `channel`'s loaded timeline (the divider's row, [`crate::screens::timeline::unread_at`]).
pub fn look_for_unread(state: &dilla_client::state::AppState, channel: ChannelId) -> Look {
    use crate::screens::timeline::{UnreadAt, unread_at};
    let marker = dilla_client::state::DividerKey {
        channel,
        thread: None,
    };
    let (Some(marker), Some(timeline)) =
        (state.dividers.get(&marker), state.timelines.get(&channel))
    else {
        return Look::Nothing;
    };
    match unread_at(timeline, state.account.user_id, *marker) {
        UnreadAt::Row(i) => Look::Found(timeline.items[i].key.clone()),
        UnreadAt::Earlier => Look::Earlier,
        UnreadAt::None => Look::Nothing,
    }
}

/// Looks until the first unread row is found: each time the row is further back than the log holds, `load` reads an earlier
/// page (it answers whether one came in, or the failure's code), until the row is found, nothing is left to read, or a load
/// brings nothing in (no progress ends the search, so it never spins). A failed load is the search's `Err`.
pub async fn reach_first_unread<Fut>(
    mut look: impl FnMut() -> Look,
    mut load: impl FnMut() -> Fut,
) -> Result<Option<String>, String>
where
    Fut: std::future::Future<Output = Result<bool, String>>,
{
    loop {
        match look() {
            Look::Found(key) => return Ok(Some(key)),
            Look::Nothing => return Ok(None),
            Look::Earlier => {
                if !load().await? {
                    return Ok(None);
                }
            }
        }
    }
}

/// Opens the pins dialog of `channel` (the channel header's pin button calls this).
pub fn open_pins(channel: ChannelId, client: Option<&Rc<Client>>, window: &Window, cx: &mut App) {
    let Some(ui) = handle(window, cx) else {
        return;
    };
    // The dialog opens first, so a read that fails at once finds it open.
    ui.update(cx, |ui, cx| ui.open_pins(channel, cx));
    if let Some(client) = client {
        let loaded = client.messages().load_pins(channel);
        let token = ui.read(cx).pins_token_of(channel);
        watch_pins_read(ui, channel, token, loaded, cx);
    }
}

/// Waits for a pins read; a failure is recorded for the dialog (error with Retry) and logged by its code only. A read
/// parked for a group that cannot be read yet answers Ok, so it keeps showing the skeleton.
pub fn watch_pins_read<E: 'static>(
    ui: gpui::Entity<MessageUi>,
    channel: ChannelId,
    token: u64,
    loaded: impl std::future::Future<Output = Result<Result<(), dilla_client::ClientError>, E>>
    + 'static,
    cx: &mut App,
) {
    cx.spawn(async move |cx| {
        let answer = loaded.await;
        cx.update(|cx| {
            if ui.update(cx, |ui, _| ui.pins_read_answered(channel, token, &answer)) {
                cx.refresh_windows();
            }
        });
    })
    .detach();
}

/// How long to wait before each look of [`read_until_unpinned`]: the first come close together, since an instance answers
/// in milliseconds, and the last about half a minute after the press.
fn unpin_looks() -> impl Iterator<Item = Duration> {
    (0..20).map(|n| Duration::from_millis((50 << n.min(6)).min(2_000)))
}

/// Reads `channel`'s pins until `listed` says that the unpinned `msg` is not among them, while the dialog is open. A dialog
/// has one such loop: a later press replaces it, with its waits from the start and the messages it still waited for. An
/// unpin's own answer comes when it is queued, and the list changes only when the instance has stored it, which nothing
/// tells the dialog. One that is still not stored after the last look (offline), or that the instance refused, leaves the
/// pin where it is. `read` answers `None` once there is no client to read with.
pub(super) fn read_until_unpinned<E: 'static, R>(
    ui: gpui::Entity<MessageUi>,
    channel: ChannelId,
    msg: MessageId,
    read: impl Fn() -> Option<R> + 'static,
    listed: impl Fn(MessageId) -> bool + 'static,
    cx: &mut App,
) where
    R: std::future::Future<Output = Result<Result<(), dilla_client::ClientError>, E>> + 'static,
{
    let waiting = ui.downgrade();
    let reads = cx.spawn(async move |cx| {
        for wait in unpin_looks() {
            cx.background_executor().timer(wait).await;
            let asked = cx.update(|cx| {
                let ui = waiting.upgrade()?;
                let ui = ui.read(cx);
                (ui.pins == Some(channel)).then(|| Some((ui.pins_token_of(channel), read()?)))?
            });
            let Some((token, loaded)) = asked else {
                break;
            };
            let answer = loaded.await;
            let going_on = cx.update(|cx| {
                let ui = waiting.upgrade()?;
                let (failed, left) = ui.update(cx, |ui, _| {
                    let failed = ui.pins_read_answered(channel, token, &answer);
                    let left = ui.unpinning.as_mut().map_or(0, |u| {
                        u.msgs.retain(|m| listed(*m));
                        u.msgs.len()
                    });
                    (failed, left)
                });
                if failed {
                    cx.refresh_windows();
                }
                (left > 0 && matches!(answer, Ok(Ok(())))).then_some(())
            });
            if going_on.is_none() {
                break;
            }
        }
        // What is still listed (refused, or not stored yet) is not waited for by a later press's loop.
        cx.update(|cx| {
            let _ = waiting.update(cx, |ui, _| {
                if let Some(u) = &mut ui.unpinning {
                    u.msgs.clear();
                }
            });
        });
    });
    ui.update(cx, |ui, _| {
        let before = ui.unpinning.take().filter(|u| u.channel == channel);
        let mut msgs = before.map_or_else(Vec::new, |u| u.msgs);
        if !msgs.contains(&msg) {
            msgs.push(msg);
        }
        ui.unpinning = Some(Unpinning {
            channel,
            msgs,
            _reads: reads,
        });
    });
}

#[cfg(test)]
mod entrance_tests {
    use super::*;
    use dilla_desktop_ui::tokens::motion as token;

    fn keys(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("k{i}")).collect()
    }

    /// MessageLog.tsx:82-83: only the last 20 rows of the first paint take `--d-enter-i` 0.., the rows before them none.
    #[test]
    fn the_first_paint_staggers_the_last_twenty_rows_40ms_apart() {
        let all = stagger(&keys(30), true);
        assert!(all[..10].iter().all(|(_, d)| d.is_zero()));
        assert_eq!(all[10].1, Duration::ZERO);
        assert_eq!(all[11].1, token::STAGGER);
        assert_eq!(all[29].1, token::STAGGER * 19);
        // A later paint (a row arriving, earlier rows loaded) staggers nothing.
        assert!(stagger(&keys(30), false).iter().all(|(_, d)| d.is_zero()));
        // Fewer than twenty rows: they take 0, 1, 2...
        let few = stagger(&keys(3), true);
        assert_eq!(few[2].1, token::STAGGER * 2);
    }

    /// The first paint's rows enter staggered; a row that arrives later enters at once; scrolling or a redraw never replays
    /// an entrance; another channel (or the timeline becoming read) mounts the log afresh; reduced motion draws nothing
    /// and plays nothing back when motion is turned on.
    #[test]
    fn rows_enter_once_and_a_remount_enters_them_again() {
        let mut ui = MessageUi::default();
        let (a, b) = (ChannelId([1; 16]), ChannelId([2; 16]));
        let t0 = Instant::now();
        let rows = keys(3);
        let first = ui.enter_log((a, true), &rows, t0, false);
        assert!(first.running && first.log.is_some());
        assert_eq!(ui.log.of("k2", t0).unwrap().1, token::STAGGER * 2);
        // A redraw much later: nothing runs, the log is over.
        let later = t0 + Duration::from_secs(5);
        assert_eq!(
            ui.enter_log((a, true), &rows, later, false),
            LogMotion::STILL
        );
        // A new row enters then, with no delay.
        let more = keys(4);
        let fresh = ui.enter_log((a, true), &more, later, false);
        assert!(fresh.running && fresh.log.is_none());
        assert_eq!(
            ui.log.of("k3", later),
            Some((Duration::ZERO, Duration::ZERO))
        );
        // Scrolling draws more or fewer rows of the log; it holds the same rows, so nothing enters again.
        let age = later + Duration::from_secs(5);
        ui.enter_log((a, true), &more, age, false);
        assert!(ui.log.of("k0", age).unwrap().0 >= Duration::from_secs(5));
        // Another channel, or the same one once it is read, mounts afresh and staggers again.
        ui.enter_log((b, false), &[], age, false);
        let again = ui.enter_log((b, true), &rows, age, false);
        assert!(again.running);
        assert_eq!(ui.log.of("k1", age).unwrap().1, token::STAGGER);
        // Reduced motion: still, and turning motion on afterwards plays nothing back.
        let mut ui = MessageUi::default();
        let reduced = ui.enter_log((a, true), &rows, t0, true);
        assert!(reduced.log.is_none() && !reduced.running);
        let on = ui.enter_log((a, true), &rows, t0 + Duration::from_millis(10), false);
        assert_eq!(on, LogMotion::STILL, "{on:?}");
    }

    /// Ruling R12: unmounting the channel log (a stage took its place) clears a log selection and the rows' geometry;
    /// a row's edit or delete clears a selection that ends in it, and leaves one that does not.
    #[test]
    fn an_unmount_edit_or_delete_of_an_endpoint_row_clears_the_selection() {
        use crate::screens::messages::selection::{Pane, TextPoint, Unit};
        let point = |key: &str| TextPoint {
            key: key.into(),
            offset: 1,
        };
        let sel = |pane| LogSelection {
            channel: ChannelId([1; 16]),
            pane,
            anchor: point("a"),
            head: point("b"),
            unit: Unit::Char,
            dragging: false,
            anchor_span: 1..1,
            anchor_print: 0,
            head_print: 0,
        };
        let mut ui = MessageUi {
            selection: Some(sel(Pane::Log)),
            ..Default::default()
        };
        ui.drop_selection_at("c");
        assert!(ui.selection.is_some(), "a row with no endpoint keeps it");
        ui.drop_selection_at("b");
        assert!(ui.selection.is_none());
        ui.selection = Some(sel(Pane::Log));
        ui.unmount_log();
        assert!(ui.selection.is_none());
        assert!(ui.log.remounts((ChannelId([1; 16]), true)));
        // A thread pane's selection is not the log's.
        ui.selection = Some(sel(Pane::Thread(MessageId([2; 16]))));
        ui.unmount_log();
        assert!(ui.selection.is_some());
    }

    /// A thread's log is the same machine keyed by the root message: it mounts per thread, staggers its first paint, enters a
    /// later reply at once, and mounts anew after the pane unmounts it (closed, or a stage took the channel log's place).
    #[test]
    fn a_log_mounts_per_key_and_anew_after_it_is_unmounted() {
        let (a, b) = (MessageId([1; 16]), MessageId([2; 16]));
        let mut log: LogEntrances<MessageId> = LogEntrances::default();
        let t0 = Instant::now();
        let rows = keys(3);
        assert!(log.remounts(a));
        let first = log.enter(a, &rows, t0, false);
        assert!(first.remounted && first.running && first.log.is_some());
        assert_eq!(log.of("k2", t0).unwrap().1, token::STAGGER * 2);
        let later = t0 + Duration::from_secs(5);
        let calm = log.enter(a, &rows, later, false);
        assert_eq!(calm, LogMotion::STILL);
        assert!(!log.remounts(a) && log.remounts(b));
        // The pane is closed and opened on the same thread: the log mounts anew and staggers again.
        log.unmount();
        assert!(log.remounts(a));
        let again = log.enter(a, &rows, later, false);
        assert!(again.remounted && again.running);
        assert_eq!(log.of("k1", later).unwrap().1, token::STAGGER);
    }

    /// A message on its way enters once: the outbox's row takes its place, and does not fade in again.
    #[test]
    fn a_queued_message_goes_on_in_the_row_it_had() {
        let mut log: LogEntrances<ChannelId> = LogEntrances::default();
        let channel = ChannelId([1; 16]);
        let t0 = Instant::now();
        log.enter(channel, &["s1".into(), "w9".into()], t0, false);
        let later = t0 + Duration::from_secs(5);
        log.enter(channel, &["s1".into(), "oab".into()], later, false);
        let since = |key| log.of(key, later).unwrap().0;
        assert_eq!(since("oab"), Duration::from_secs(5));
        let after = later + Duration::from_secs(5);
        log.enter(
            channel,
            &["s1".into(), "oab".into(), "s2".into()],
            after,
            false,
        );
        assert_eq!(log.of("s2", after).unwrap().0, Duration::ZERO);
    }
}

#[cfg(test)]
mod trust_tests {
    use super::*;
    use dilla_client::state::dms::{DM_KIND_PAIR, DmSummary};
    use dilla_client::state::trust::{SendBlock, TrustBlock, TrustSummary};
    use dilla_client::state::{AppState, ChannelGroupState, TimelineItemState, UserId};
    use std::sync::Arc;

    /// A DM with Mira; `held`: her identity changed and the core's gate holds the DM.
    fn dm(held: bool) -> (SlotCx, TimelineItem) {
        let (me, mira, channel) = (UserId([8; 16]), UserId([3; 16]), ChannelId([5; 16]));
        let mut s = AppState::default();
        s.account.user_id = Some(me);
        s.dms.list = Some(vec![DmSummary {
            id: channel,
            kind: DM_KIND_PAIR,
            members: vec![me, mira],
            deleted: Vec::new(),
            group: ChannelGroupState::Active,
        }]);
        s.trust.loaded = true;
        if held {
            s.trust.contacts.push(TrustSummary {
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
            s.trust.send_blocks.insert(
                channel,
                SendBlock {
                    code: TrustBlock::UmkChanged,
                    own: false,
                },
            );
        }
        let item = TimelineItem {
            provenance: Default::default(),
            previews: Vec::new(),
            key: "s1".into(),
            state: TimelineItemState::Ok,
            reason: String::new(),
            sender_user: Some(me),
            sender_device: None,
            own: true,
            bot: false,
            ts: 1,
            body: "on it after standup".into(),
            msg_id: Some(MessageId([1; 16])),
            seq: Some(1),
            edited: false,
            reply: None,
            reactions: Vec::new(),
            pinned: false,
            attachments: Vec::new(),
            mention: false,
            actions: Vec::new(),
        };
        let ctx = SlotCx {
            channel: Some(channel),
            state: Arc::new(s),
            ..SlotCx::default()
        };
        (ctx, item)
    }

    /// Task 2c fix round 1: an edit is a send into the conversation, so the trust gate that pauses the composer keeps the
    /// editor shut, and an editor opened before the gate closed cannot save (Save and Enter both run `save_edit`). The
    /// control: the open DM edits and saves.
    #[gpui::test]
    fn a_changed_member_keeps_the_editor_from_opening_and_saving(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let window = cx.add_empty_window();
        let (held, item) = dm(true);
        let (open, _) = dm(false);
        window.update(|window, cx| {
            let ui = ui_for_test(window.window_handle().window_id(), cx);
            ui.update(cx, |ui, cx| {
                ui.ctx = Some(held.clone());
                ui.begin_edit(&held, &item, window, cx);
                assert!(ui.editing.is_empty(), "no editor while the gate holds");
                ui.ctx = Some(open.clone());
                ui.begin_edit(&open, &item, window, cx);
                assert!(!ui.editing.is_empty(), "the open DM edits");
                assert!(ui.can_save(&item.key, cx));
                // The gate closes while the editor is open.
                ui.ctx = Some(held.clone());
                assert!(!ui.can_save(&item.key, cx), "no save while the gate holds");
                ui.save_edit(&item.key, cx);
                assert!(!ui.editing.is_empty(), "the edit was not taken");
                ui.ctx = Some(open.clone());
                ui.save_edit(&item.key, cx);
                assert!(ui.editing.is_empty(), "the open DM saves");
                // Sent from another of the viewer's devices: edited and saved the same. Another person's opens nothing.
                let mut from_phone = item.clone();
                from_phone.own = false;
                ui.begin_edit(&open, &from_phone, window, cx);
                assert!(!ui.editing.is_empty(), "the message from the phone edits");
                ui.save_edit(&item.key, cx);
                assert!(ui.editing.is_empty(), "and saves");
                from_phone.sender_user = Some(UserId([0xee; 16]));
                ui.begin_edit(&open, &from_phone, window, cx);
                assert!(ui.editing.is_empty(), "another person's does not");
            });
        });
    }

    /// An editor nothing was changed in shows the message as it is now: when Edit is pressed again, when another device
    /// changed it, and not at all once it is deleted. One with own words keeps them, and is not saved to a deleted message.
    #[gpui::test]
    fn an_editor_follows_its_message_until_it_is_typed_in(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let window = cx.add_empty_window();
        let (open, item) = dm(false);
        let now = |body: &str, state| TimelineItem {
            body: body.into(),
            state,
            ..item.clone()
        };
        let (ok, deleted) = (TimelineItemState::Ok, TimelineItemState::Deleted);
        window.update(|window, cx| {
            let ui = ui_for_test(window.window_handle().window_id(), cx);
            ui.update(cx, |ui, cx| {
                let text = |ui: &MessageUi, cx: &App| {
                    let e = ui.editing.get(&item.key)?;
                    Some(e.input.read(cx).value().to_string())
                };
                ui.ctx = Some(open.clone());
                ui.begin_edit(&open, &item, window, cx);
                ui.begin_edit(&open, &now("again", ok), window, cx);
                assert_eq!(text(ui, cx).as_deref(), Some("again"));
                ui.settle_edit(&open, &now("from the phone", ok), window, cx);
                assert_eq!(text(ui, cx).as_deref(), Some("from the phone"));
                let input = ui.editing[&item.key].input.clone();
                assert!(input.read(cx).focus_handle(cx).is_focused(window));
                ui.settle_edit(&open, &now("", deleted), window, cx);
                assert_eq!(text(ui, cx), None);

                ui.begin_edit(&open, &item, window, cx);
                let input = ui.editing[&item.key].input.clone();
                input.update(cx, |s, cx| s.set_value("own words", window, cx));
                ui.settle_edit(&open, &now("from the phone", ok), window, cx);
                ui.begin_edit(&open, &now("from the phone", ok), window, cx);
                assert!(ui.can_save(&item.key, cx));
                ui.settle_edit(&open, &now("", deleted), window, cx);
                assert!(!ui.can_save(&item.key, cx));
                ui.save_edit(&item.key, cx);
                assert_eq!(text(ui, cx).as_deref(), Some("own words"));
            });
        });
    }

    /// Final fixes D16: the edit field shows a custom emoji as `:name:`, not its raw token, and a save sends the token
    /// back; a `:name:` typed in the edit stays text.
    #[gpui::test]
    fn an_edit_shows_an_emoji_by_name_and_saves_its_token(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let window = cx.add_empty_window();
        let (open, mut item) = dm(false);
        let id = "5a".repeat(16);
        item.body = format!("hi <:party:{id}> there");
        window.update(|window, cx| {
            let ui = ui_for_test(window.window_handle().window_id(), cx);
            ui.update(cx, |ui, cx| {
                ui.ctx = Some(open.clone());
                ui.begin_edit(&open, &item, window, cx);
                let e = ui.editing.get(&item.key).expect("the editor opened");
                assert_eq!(e.input.read(cx).value().as_ref(), "hi :party: there");
                assert_eq!(e.encoded(cx), item.body, "the save sends the token back");
            });
            let input = ui.read(cx).editing[&item.key].input.clone();
            input.update(cx, |s, cx| {
                s.set_value("hi :party: there :party:", window, cx)
            });
            ui.update(cx, |ui, cx| {
                let value = ui.editing[&item.key].input.read(cx).value().to_string();
                ui.editing.get_mut(&item.key).unwrap().picks.changed(&value);
                assert_eq!(
                    ui.editing[&item.key].encoded(cx),
                    format!("hi <:party:{id}> there :party:"),
                    "only the message's own emoji is a token"
                );
            });
        });
    }

    /// A refused save is said, never dropped: the changed-key copy for the trust gate, the code otherwise.
    #[test]
    fn a_refused_edit_says_why() {
        use dilla_client::ClientError;
        assert_eq!(edit_refusal::<()>(Ok(Ok(()))), None);
        assert_eq!(
            edit_refusal::<()>(Ok(Err(ClientError::Sync("E_UMK_CHANGED".into())))).as_deref(),
            Some(crate::strings::t("privacy.changed"))
        );
        assert_eq!(
            edit_refusal::<()>(Ok(Err(ClientError::Sync("E_CREDENTIAL".into())))),
            Some(crate::strings::tf(
                "shell.banner.commandError",
                &[("code", "E_CREDENTIAL")]
            ))
        );
        assert_eq!(
            edit_refusal(Err(())),
            Some(crate::strings::tf(
                "shell.banner.commandError",
                &[("code", "E_STOPPED")]
            ))
        );
    }
}

#[cfg(test)]
mod unread_tests {
    use super::*;
    use dilla_client::state::{DeviceId, DividerKey, TimelineItemState};
    use std::cell::RefCell;

    const CH: ChannelId = ChannelId([1; 16]);

    /// Runs a future that never waits (the closures here answer at once).
    fn ready<F: std::future::Future>(f: F) -> F::Output {
        let mut f = std::pin::pin!(f);
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        match f.as_mut().poll(&mut cx) {
            std::task::Poll::Ready(v) => v,
            std::task::Poll::Pending => panic!("the future waited"),
        }
    }

    fn row(seq: u64, own: bool) -> TimelineItem {
        TimelineItem {
            provenance: Default::default(),
            previews: Vec::new(),
            key: format!("m{seq}"),
            state: TimelineItemState::Ok,
            reason: String::new(),
            sender_user: Some(UserId([if own { 1 } else { 2 }; 16])),
            sender_device: Some(DeviceId([1; 16])),
            own,
            bot: false,
            ts: seq,
            body: "hi".into(),
            msg_id: Some(MessageId([seq as u8; 16])),
            seq: Some(seq),
            edited: false,
            reply: None,
            reactions: Vec::new(),
            pinned: false,
            attachments: Vec::new(),
            mention: false,
            actions: Vec::new(),
        }
    }

    fn state_of(
        rows: std::ops::RangeInclusive<u64>,
        has_earlier: bool,
        marker: u64,
    ) -> dilla_client::state::AppState {
        let mut state = dilla_client::state::AppState::default();
        state.timelines.insert(
            CH,
            dilla_client::state::Timeline {
                channel_id: CH,
                group: Default::default(),
                items: rows.map(|n| row(n, false)).collect(),
                has_earlier,
            },
        );
        state.dividers.insert(
            DividerKey {
                channel: CH,
                thread: None,
            },
            marker,
        );
        state
    }

    /// The fixture timeline holds rows after the divider only (4..=6, the marker at 2, more before them): the first look says
    /// the first unread is further back, a page load brings 1..=3 in, and the jump target is the divider's row, seq 3.
    #[test]
    fn jump_to_first_unread_loads_earlier_until_it_reaches_the_divider() {
        let state = RefCell::new(state_of(4..=6, true, 2));
        assert_eq!(look_for_unread(&state.borrow(), CH), Look::Earlier);
        let loads = RefCell::new(0);
        let found = ready(reach_first_unread(
            || look_for_unread(&state.borrow(), CH),
            || {
                *loads.borrow_mut() += 1;
                *state.borrow_mut() = state_of(1..=6, false, 2);
                async { Ok(true) }
            },
        ));
        assert_eq!(found, Ok(Some("m3".to_owned())));
        assert_eq!(
            *loads.borrow(),
            1,
            "one page was read, then the row was there"
        );
    }

    /// A load that brings nothing in ends the search with no jump; a log with nothing unread never loads.
    #[test]
    fn the_search_ends_when_nothing_is_left_or_nothing_is_unread() {
        let state = state_of(4..=6, true, 2);
        let found = ready(reach_first_unread(
            || look_for_unread(&state, CH),
            || async { Ok(false) },
        ));
        assert_eq!(
            found,
            Ok(None),
            "a load that brings nothing in ends it quietly"
        );
        // A load that errors surfaces its code.
        let failed = ready(reach_first_unread(
            || look_for_unread(&state, CH),
            || async { Err("E_NETWORK".to_owned()) },
        ));
        assert_eq!(failed, Err("E_NETWORK".to_owned()));
        let read = state_of(1..=3, false, 3);
        let found = ready(reach_first_unread(
            || look_for_unread(&read, CH),
            || async { panic!("nothing to load") },
        ));
        assert_eq!(found, Ok(None));
    }
}

#[cfg(test)]
mod pins_state_tests {
    use super::*;

    type Answer = Result<Result<(), dilla_client::ClientError>, ()>;
    fn failed() -> Answer {
        Ok(Err(dilla_client::ClientError::Sync("E_X".into())))
    }

    fn open(ui: &mut MessageUi, c: ChannelId) -> u64 {
        ui.pins = Some(c);
        ui.pins_error.remove(&c);
        ui.bump_pins(c)
    }

    /// A parked read answers Ok(Ok(())) with no pins: nothing is recorded, so the dialog keeps its skeleton.
    #[test]
    fn a_parked_pins_read_shows_the_skeleton_not_the_error() {
        use super::super::dialogs::{PinsView, pins_view};
        let mut ui = MessageUi::default();
        let c = ChannelId([1; 16]);
        let t = open(&mut ui, c);
        let parked: Answer = Ok(Ok(()));
        assert!(!ui.pins_read_answered(c, t, &parked));
        assert!(ui.pins_error.is_empty());
        assert_eq!(
            pins_view(None, ui.pins_error.contains(&c)),
            PinsView::Loading
        );
        // A real failure is recorded.
        assert!(ui.pins_read_answered(c, t, &failed()));
    }

    #[test]
    fn retry_clears_the_error_and_reads_once() {
        let mut ui = MessageUi::default();
        let c = ChannelId([1; 16]);
        let t = open(&mut ui, c);
        assert!(ui.pins_read_answered(c, t, &failed()));
        let mut reads = 0;
        // Two presses within one frame: the second finds no failure.
        ui.retry_pins(c, |_| reads += 1);
        ui.retry_pins(c, |_| reads += 1);
        assert_eq!(reads, 1);
        assert!(ui.pins_error.is_empty());
    }

    /// The reads after an unpin whose message leaves the list at the `gone`th one (`None`: never), with the dialog closed
    /// after `open_ms`: how many there were, and whether the dialog says that a read failed.
    fn reads_after_an_unpin(
        cx: &mut gpui::TestAppContext,
        gone: Option<u32>,
        open_ms: u64,
        answer: fn() -> Answer,
    ) -> (u32, bool) {
        let c = ChannelId([1; 16]);
        let ui = cx.new(|_| MessageUi::default());
        ui.update(cx, |ui, _| open(ui, c));
        let reads = Rc::new(std::cell::Cell::new(0));
        let (count, seen) = (reads.clone(), reads.clone());
        cx.update(|cx| {
            read_until_unpinned(
                ui.clone(),
                c,
                MessageId([1; 16]),
                move || {
                    count.set(count.get() + 1);
                    Some(std::future::ready(answer()))
                },
                move |_| gone.is_none_or(|n| seen.get() < n),
                cx,
            );
        });
        for ms in (0..60_000).step_by(50) {
            if ms == open_ms {
                ui.update(cx, |ui, _| ui.pins = None);
            }
            cx.run_until_parked();
            cx.executor().advance_clock(Duration::from_millis(50));
        }
        cx.run_until_parked();
        let failed = ui.read_with(cx, |ui, _| !ui.pins_error.is_empty());
        (reads.get(), failed)
    }

    /// The unpin is only queued when it answers: the list is read until the pin is gone from it.
    #[gpui::test]
    fn the_pins_are_read_until_the_unpinned_one_is_gone(cx: &mut gpui::TestAppContext) {
        const ALWAYS: u64 = u64::MAX;
        let ok: fn() -> Answer = || Ok(Ok(()));
        assert_eq!(
            reads_after_an_unpin(cx, Some(1), ALWAYS, ok),
            (1, false),
            "stored at once"
        );
        assert_eq!(
            reads_after_an_unpin(cx, Some(4), ALWAYS, ok),
            (4, false),
            "stored a moment later"
        );
        // Never stored: the reads end by themselves, and the dialog's closing ends them at once.
        assert_eq!(reads_after_an_unpin(cx, None, ALWAYS, ok), (20, false));
        assert_eq!(reads_after_an_unpin(cx, None, 200, ok), (2, false));
        // A failed read is the dialog's error, and its Retry reads again.
        assert_eq!(reads_after_an_unpin(cx, None, ALWAYS, failed), (1, true));
    }

    /// One dialog reads in one loop, however often Unpin is pressed: a later press starts its waits anew, and it goes on
    /// until every message unpinned meanwhile is gone.
    #[gpui::test]
    fn two_presses_of_unpin_read_in_one_loop(cx: &mut gpui::TestAppContext) {
        // The message each press unpins, the reads after which each is gone (`None`: never), and how many reads there are.
        let (a, b) = (MessageId([1; 16]), MessageId([2; 16]));
        for (presses, gone, expected) in [
            ([a, a], [None, None], 20),
            ([a, b], [None, None], 20),
            ([a, b], [Some(6), Some(2)], 6),
            ([a, b], [Some(2), Some(6)], 6),
        ] {
            let c = ChannelId([1; 16]);
            let ui = cx.new(|_| MessageUi::default());
            ui.update(cx, |ui, _| open(ui, c));
            let reads = Rc::new(std::cell::Cell::new(0));
            for msg in presses {
                let (count, seen) = (reads.clone(), reads.clone());
                cx.update(|cx| {
                    read_until_unpinned(
                        ui.clone(),
                        c,
                        msg,
                        move || {
                            count.set(count.get() + 1);
                            Some(std::future::ready(Answer::Ok(Ok(()))))
                        },
                        move |m| gone[usize::from(m == b)].is_none_or(|n| seen.get() < n),
                        cx,
                    );
                });
            }
            for _ in 0..1_200 {
                cx.run_until_parked();
                cx.executor().advance_clock(Duration::from_millis(50));
            }
            assert_eq!(reads.get(), expected, "{gone:?}");
        }
    }

    #[test]
    fn a_failure_after_the_dialog_closed_leaves_nothing_behind() {
        let mut ui = MessageUi::default();
        let c = ChannelId([1; 16]);
        let t = open(&mut ui, c);
        ui.pins = None;
        assert!(!ui.pins_read_answered(c, t, &failed()));
        assert!(ui.pins_error.is_empty());
        let mut reads = 0;
        ui.retry_pins(c, |_| reads += 1);
        assert_eq!(reads, 0);
    }

    /// Read 1 fails late, after a reopen (or retry) whose read 2 succeeded: no error is recorded.
    #[test]
    fn a_late_failure_of_an_earlier_read_records_nothing() {
        let mut ui = MessageUi::default();
        let c = ChannelId([1; 16]);
        let read1 = open(&mut ui, c);
        let read2 = open(&mut ui, c);
        let ok: Answer = Ok(Ok(()));
        assert!(!ui.pins_read_answered(c, read2, &ok));
        assert!(!ui.pins_read_answered(c, read1, &failed()));
        assert!(ui.pins_error.is_empty());
        // The same through a retry: read 3 is the retry of a failed read 2.
        assert!(ui.pins_read_answered(c, read2, &failed()));
        let mut read3 = 0;
        ui.retry_pins(c, |t| read3 = t);
        assert!(
            !ui.pins_read_answered(c, read2, &failed()),
            "the failed read answering again"
        );
        assert!(ui.pins_error.is_empty());
        assert!(ui.pins_read_answered(c, read3, &failed()));
    }
}
