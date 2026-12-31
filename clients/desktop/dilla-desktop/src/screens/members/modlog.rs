//! The moderation log's pages (integration 3, step 5: Task 14's section on Task 21's `BotAdmin::moderation_page`), as
//! packages/web/src/screens/admin/ModerationLog.tsx keeps them: each page is a sealed Bot read (automatic cases, manual
//! evidence, and since batch 4 the server's voice moderation actions) the Bot answers directly. [`Log`] is the pure part;
//! the section draws it.

use dilla_client::ClientError;
use dilla_client::state::bot_admin::{ModerationCase, ModerationPage, VoiceAction, VoiceCase};
use dilla_client::state::{AppState, ChannelId, CommunityId, UserId};

/// ModerationLog.tsx `MAX_DISPLAY_CASES`.
pub const MAX_DISPLAY_CASES: usize = 100;
/// The v1 status the Bot answers when the reader may not view the audit log.
const FORBIDDEN: u8 = 2;
/// A Bot's refusal of an operation it does not offer: an older Bot's of the voice page.
const UNSUPPORTED: &str = "E_BOT_UNSUPPORTED";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    Sending,
    Ready,
    Denied,
    Unavailable,
    Error,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    Automatic,
    #[default]
    Manual,
    /// The server's voice moderation actions (batch 4), which the Bot sealed from its feed.
    Voice,
}

impl Source {
    /// The Bot operation that reads this source's page.
    pub fn operation(self) -> u64 {
        match self {
            Source::Automatic => dilla_client::state::bot_admin::MODERATION_CASES,
            Source::Manual => dilla_client::state::bot_admin::MODERATION_EVIDENCE,
            Source::Voice => dilla_client::state::bot_admin::MODERATION_VOICE,
        }
    }

    /// Whether the source pages on with a cursor (automatic cases only say more exist).
    fn paged(self) -> bool {
        self != Source::Automatic
    }
}

/// One community's log as the section shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Log {
    pub community: Option<CommunityId>,
    pub phase: Phase,
    pub source: Source,
    pub cases: Vec<ModerationCase>,
    /// The voice source's rows (batch 4).
    pub voice: Vec<VoiceCase>,
    /// The manual evidence's or the voice actions' next page.
    pub cursor: Option<String>,
    pub automatic_more: bool,
    /// The Bot does not offer the voice page (an older Bot refused it): its source is not shown.
    pub voice_hidden: bool,
    /// Server settings -> Moderation log asked for its first kind (Automatic) on open.
    pub opened: bool,
    generation: u64,
}

impl Log {
    /// The section shows `community`: another community's log starts over.
    pub fn show(&mut self, community: CommunityId) {
        if self.community != Some(community) {
            *self = Log {
                community: Some(community),
                generation: self.generation + 1,
                ..Log::default()
            };
        }
    }

    /// The history is closed (the `/modlog` dialog's end): what it loaded goes, and a load still out lands on nothing.
    pub fn clear(&mut self) {
        *self = Log {
            generation: self.generation + 1,
            ..Log::default()
        };
    }

    /// A load of `source` (after `after`, manual and voice only) starts: its generation, or `None` while one is out.
    pub fn begin(
        &mut self,
        source: Source,
        after: Option<String>,
    ) -> Option<(u64, Option<String>)> {
        if self.phase == Phase::Sending {
            return None;
        }
        // Automatic cases have no cursor: every automatic load is a first page.
        let after = if source.paged() { after } else { None };
        self.generation += 1;
        self.source = source;
        if after.is_none() {
            self.cases.clear();
            self.voice.clear();
        }
        self.phase = Phase::Sending;
        Some((self.generation, after))
    }

    /// The answer of the load `generation` landed; a later load or another community makes it stale.
    pub fn land(&mut self, generation: u64, answer: Result<ModerationPage, ClientError>) {
        if generation != self.generation {
            return;
        }
        let page = match answer {
            Ok(page) => page,
            Err(ClientError::Sync(code)) if self.source == Source::Voice && code == UNSUPPORTED => {
                // An older Bot has no voice page: the source goes, and nothing is wrong with the log.
                self.voice_hidden = true;
                self.phase = Phase::Idle;
                return;
            }
            Err(_) => {
                self.phase = Phase::Error;
                return;
            }
        };
        if page.status == FORBIDDEN {
            self.cases.clear();
            self.voice.clear();
            self.phase = Phase::Denied;
            return;
        }
        if page.status != 0 {
            self.phase = Phase::Unavailable;
            return;
        }
        for row in page.cases {
            if self.cases.len() < MAX_DISPLAY_CASES && !self.cases.iter().any(|c| c.key == row.key)
            {
                self.cases.push(row);
            }
        }
        for row in page.voice {
            if self.voice.len() < MAX_DISPLAY_CASES && !self.voice.iter().any(|c| c.key == row.key)
            {
                self.voice.push(row);
            }
        }
        self.cursor = if self.source.paged() {
            page.next_cursor.clone()
        } else {
            None
        };
        self.automatic_more = self.source == Source::Automatic && page.next_cursor.is_some();
        self.phase = Phase::Ready;
    }

    /// "Load more" is offered: manual evidence or voice actions with a next page, under the display cap.
    pub fn more(&self) -> Option<&str> {
        let shown = if self.source == Source::Voice {
            self.voice.len()
        } else {
            self.cases.len()
        };
        (self.phase == Phase::Ready && self.source.paged() && shown < MAX_DISPLAY_CASES)
            .then_some(self.cursor.as_deref())
            .flatten()
    }

    /// The ready answer had nothing to show and nothing more to read.
    pub fn empty(&self) -> bool {
        self.phase == Phase::Ready
            && match self.source {
                Source::Manual => self.cases.is_empty() && self.cursor.is_none(),
                Source::Automatic => self.cases.is_empty() && !self.automatic_more,
                Source::Voice => self.voice.is_empty() && self.cursor.is_none(),
            }
    }
}

/// How a line of `community`'s log names `channel`: `#name`, or one phrase for a channel that this account may not view
/// and for one that is gone. The app cannot tell them apart, and does not say that a hidden one is there.
pub fn channel_named(state: &AppState, community: CommunityId, channel: ChannelId) -> String {
    use dilla_client::features::notify::visible_channel_name;
    channel_label(visible_channel_name(state, Some(community), &channel.hex()).as_deref())
}

fn channel_label(name: Option<&str>) -> String {
    match name {
        Some(name) => format!("#{name}"),
        None => crate::strings::t("admin.bot.moderationLog.unknownChannel").to_owned(),
    }
}

impl Log {
    /// The note the log's phase shows, if any: the refusal, or the error in the terms of the source that was loading.
    pub fn notice(&self) -> Option<&'static str> {
        let voice = self.source == Source::Voice;
        match self.phase {
            Phase::Denied => Some("admin.bot.moderationLog.denied"),
            Phase::Error if voice => Some("admin.bot.moderationLog.voiceError"),
            Phase::Error => Some("admin.bot.moderationLog.error"),
            Phase::Unavailable if voice => Some("admin.bot.moderationLog.voiceUnavailable"),
            Phase::Unavailable => Some("admin.bot.moderationLog.responseUnavailable"),
            _ => None,
        }
    }
}

/// One voice case as the log reads it (`admin.bot.moderationLog.voice*`): `name` names a member (falling back as the log
/// does) and `channel` a channel as [`channel_label`] does.
pub fn voice_line(
    case: &VoiceCase,
    name: impl Fn(UserId) -> String,
    channel: impl Fn(ChannelId) -> String,
) -> String {
    let (actor, target) = (name(case.actor), name(case.target));
    let key = match case.action {
        VoiceAction::Mute => "admin.bot.moderationLog.voiceMute",
        VoiceAction::Unmute => "admin.bot.moderationLog.voiceUnmute",
        VoiceAction::Deafen => "admin.bot.moderationLog.voiceDeafen",
        VoiceAction::Undeafen => "admin.bot.moderationLog.voiceUndeafen",
        VoiceAction::Move => "admin.bot.moderationLog.voiceMove",
        VoiceAction::Disconnect => "admin.bot.moderationLog.voiceDisconnect",
    };
    let from = channel(case.channel);
    let to = case.to_channel.map(&channel).unwrap_or_default();
    crate::strings::tf(
        key,
        &[
            ("actor", actor.as_str()),
            ("target", target.as_str()),
            ("channel", from.as_str()),
            ("from", from.as_str()),
            ("to", to.as_str()),
        ],
    )
}

/// One window's log, and the client (by the address of its `Rc<Client>`) whose sealed reads filled it (final review I4:
/// per window, and emptied when that client is released).
#[derive(Default)]
struct WindowLog {
    log: Log,
    reader: usize,
    /// Feature `test-hooks`: a test's Bot, which answers each page at once.
    #[cfg(feature = "test-hooks")]
    test_pages: Option<TestPages>,
}

/// A test's Bot (feature `test-hooks`): the page of `source` after the cursor.
#[cfg(feature = "test-hooks")]
pub type TestPages = std::rc::Rc<
    dyn Fn(Source, Option<String>) -> Result<ModerationPage, dilla_client::ClientError>,
>;

/// Tests (feature `test-hooks`): `window`'s log reads its pages from `pages`, at once, with no client.
#[cfg(feature = "test-hooks")]
pub fn set_test_pages(window: gpui::WindowId, pages: TestPages, cx: &mut gpui::App) {
    crate::per_window::get_mut::<WindowLog>(window, cx).test_pages = Some(pages);
}

/// The test Bot of `window`, if a test set one.
#[cfg(feature = "test-hooks")]
pub(super) fn test_pages(window: gpui::WindowId, cx: &gpui::App) -> Option<TestPages> {
    let set = crate::per_window::get::<WindowLog>(window, cx).and_then(|w| w.test_pages.clone());
    #[cfg(feature = "automation")]
    let set = set.or_else(|| FIXTURE_PAGES.with_borrow(Clone::clone));
    set
}

#[cfg(feature = "automation")]
thread_local! {
    static FIXTURE_PAGES: std::cell::RefCell<Option<TestPages>> = const { std::cell::RefCell::new(None) };
}

/// The Bot of a drawn world, for every window without one of its own (fixtures only).
#[cfg(feature = "automation")]
pub(crate) fn set_fixture_pages(pages: Option<TestPages>) {
    FIXTURE_PAGES.set(pages);
}

/// A copy of `window`'s log, as the section draws it.
pub fn log_of(window: gpui::WindowId, cx: &gpui::App) -> Log {
    crate::per_window::get::<WindowLog>(window, cx)
        .map(|w| w.log.clone())
        .unwrap_or_default()
}

/// Changes `window`'s log.
pub fn with_log<R>(window: gpui::WindowId, cx: &mut gpui::App, f: impl FnOnce(&mut Log) -> R) -> R {
    f(&mut crate::per_window::get_mut::<WindowLog>(window, cx).log)
}

/// The client whose reads fill `window`'s log now.
pub fn set_reader(window: gpui::WindowId, reader: usize, cx: &mut gpui::App) {
    crate::per_window::get_mut::<WindowLog>(window, cx).reader = reader;
}

/// The client `reader` is released (Forget, sign-out): every log it filled goes, decrypted excerpts and all.
pub fn release_reader(reader: usize, cx: &mut gpui::App) {
    crate::per_window::retain::<WindowLog>(cx, |_, w| w.reader != reader);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn case(key: &str) -> ModerationCase {
        ModerationCase {
            key: key.to_owned(),
            channel_id: String::new(),
            actor_id: String::new(),
            message_id: String::new(),
            revision: String::new(),
            reason: "spam".into(),
            action: "delete".into(),
            excerpt: "buy now".into(),
            received_at: "1794481738".into(),
        }
    }

    fn page(status: u8, keys: &[&str], next: Option<&str>) -> ModerationPage {
        ModerationPage {
            status,
            cases: keys.iter().map(|k| case(k)).collect(),
            voice: Vec::new(),
            next_cursor: next.map(str::to_owned),
        }
    }

    fn voice_case(key: &str, action: VoiceAction, to: Option<ChannelId>) -> VoiceCase {
        VoiceCase {
            key: key.to_owned(),
            actor: UserId([1; 16]),
            target: UserId([2; 16]),
            action,
            channel: ChannelId([3; 16]),
            to_channel: to,
            at: 1_800_000_000,
        }
    }

    fn voice_page(keys: &[&str], next: Option<&str>) -> ModerationPage {
        ModerationPage {
            status: 0,
            cases: Vec::new(),
            voice: keys
                .iter()
                .map(|k| voice_case(k, VoiceAction::Mute, None))
                .collect(),
            next_cursor: next.map(str::to_owned),
        }
    }

    /// Batch 4: the voice source reads operation 65, pages on with its cursor, keeps its rows apart from the cases, and
    /// goes when an older Bot refuses the operation it does not offer.
    #[test]
    fn the_voice_source_reads_operation_65() {
        assert_eq!(Source::Voice.operation(), 65);
        let mut log = Log::default();
        log.show(CommunityId([7; 16]));
        let (g, after) = log.begin(Source::Voice, Some("ab".into())).unwrap();
        assert_eq!(
            after.as_deref(),
            Some("ab"),
            "the voice page takes a cursor"
        );
        log.land(g, Ok(voice_page(&["v1", "v2"], Some("0c"))));
        assert_eq!(log.phase, Phase::Ready);
        assert!(log.cases.is_empty());
        let keys: Vec<&str> = log.voice.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, ["v1", "v2"]);
        assert_eq!(log.more(), Some("0c"));
        let (g, _) = log.begin(Source::Voice, Some("0c".into())).unwrap();
        log.land(g, Ok(voice_page(&["v2", "v3"], None)));
        assert_eq!(log.voice.len(), 3, "appended without the repeat");
        assert_eq!(log.more(), None);
        assert!(!log.empty());
        let (g, _) = log.begin(Source::Voice, None).unwrap();
        log.land(g, Ok(voice_page(&[], None)));
        assert!(log.empty(), "nothing to show and nothing more");
        // An older Bot answers E_BOT_UNSUPPORTED: the voice source is hidden, the log is not in error.
        let (g, _) = log.begin(Source::Voice, None).unwrap();
        log.land(g, Err(ClientError::Sync("E_BOT_UNSUPPORTED".into())));
        assert!(log.voice_hidden);
        assert_eq!(log.phase, Phase::Idle);
        // The same refusal of another source is an error, as before.
        let mut other = Log::default();
        let (g, _) = other.begin(Source::Manual, None).unwrap();
        other.land(g, Err(ClientError::Sync("E_BOT_UNSUPPORTED".into())));
        assert!(!other.voice_hidden && other.phase == Phase::Error);
    }

    /// A move reads as one line naming the actor, the target and both channels; an unknown member falls back as the
    /// log does, and a channel that is gone reads as "a hidden or deleted channel", with no '#'.
    #[test]
    fn a_voice_move_reads_as_one_line() {
        let moved = voice_case("v", VoiceAction::Move, Some(ChannelId([4; 16])));
        let name = |u: UserId| match u.0[0] {
            1 => "Ada".to_owned(),
            _ => "unknown".to_owned(),
        };
        let lobby = |c: ChannelId| {
            channel_label(if c.0[0] == 3 {
                Some("lobby")
            } else {
                Some("stage")
            })
        };
        assert_eq!(
            voice_line(&moved, name, lobby),
            "Ada moved unknown from #lobby to #stage"
        );
        let muted = voice_case("m", VoiceAction::Mute, None);
        assert_eq!(voice_line(&muted, name, lobby), "Ada server-muted unknown");
        let gone = voice_case("d", VoiceAction::Disconnect, None);
        assert_eq!(
            voice_line(&gone, name, |_| channel_label(None)),
            "Ada disconnected unknown from a hidden or deleted channel"
        );
    }

    /// A failed voice load says so in voice terms, never as manual moderation evidence.
    #[test]
    fn a_failed_voice_load_names_voice_actions() {
        let mut log = Log::default();
        let (g, _) = log.begin(Source::Voice, None).unwrap();
        log.land(g, Err(ClientError::Sync("E_NETWORK".into())));
        assert_eq!(log.notice(), Some("admin.bot.moderationLog.voiceError"));
        let (g, _) = log.begin(Source::Voice, None).unwrap();
        log.land(
            g,
            Ok(ModerationPage {
                status: 5,
                ..voice_page(&[], None)
            }),
        );
        assert_eq!(
            log.notice(),
            Some("admin.bot.moderationLog.voiceUnavailable")
        );
        let (g, _) = log.begin(Source::Manual, None).unwrap();
        log.land(g, Err(ClientError::Sync("E_NETWORK".into())));
        assert_eq!(log.notice(), Some("admin.bot.moderationLog.error"));
        let (g, _) = log.begin(Source::Manual, None).unwrap();
        log.land(g, Ok(page(5, &[], None)));
        assert_eq!(
            log.notice(),
            Some("admin.bot.moderationLog.responseUnavailable")
        );
        let (g, _) = log.begin(Source::Manual, None).unwrap();
        log.land(g, Ok(page(2, &[], None)));
        assert_eq!(log.notice(), Some("admin.bot.moderationLog.denied"));
    }

    /// Integration 3, final review I4: each window keeps its own log, and a release of the client that read it empties
    /// it (decrypted excerpts never outlive Forget or a sign-out); another window's log, of another client, stays.
    #[gpui::test]
    fn each_window_keeps_its_own_log_and_release_empties_it(cx: &mut gpui::TestAppContext) {
        let a = cx
            .add_empty_window()
            .update(|w, _| w.window_handle().window_id());
        let b = cx
            .add_empty_window()
            .update(|w, _| w.window_handle().window_id());
        cx.update(|cx| {
            for (w, community, key, client) in [(a, 7u8, "a", 1usize), (b, 8, "b", 2)] {
                with_log(w, cx, |log| {
                    log.show(CommunityId([community; 16]));
                    let (g, _) = log.begin(Source::Manual, None).unwrap();
                    log.land(g, Ok(page(0, &[key], None)));
                });
                set_reader(w, client, cx);
            }
            assert_eq!(log_of(a, cx).cases[0].key, "a");
            assert_eq!(
                log_of(b, cx).cases[0].key,
                "b",
                "two windows never share a log"
            );
            release_reader(1, cx);
            let gone = log_of(a, cx);
            assert!(
                gone.cases.is_empty() && gone.phase == Phase::Idle,
                "released: empty"
            );
            assert_eq!(
                log_of(b, cx).cases[0].key,
                "b",
                "the other client's log stays"
            );
        });
    }

    /// ModerationLog.tsx: one load at a time; manual pages append (deduplicated, capped at 100) and offer "Load more"
    /// with the next cursor; an automatic page only says more exist; status 2 is the Bot's refusal, any other status
    /// "unavailable", a transport error "error"; a stale answer and another community's start over change nothing.
    #[test]
    fn the_log_reads_pages_as_the_web_does() {
        let mut log = Log::default();
        log.show(CommunityId([7; 16]));
        let (g, after) = log.begin(Source::Manual, None).unwrap();
        assert_eq!(after, None);
        assert!(
            log.begin(Source::Automatic, None).is_none(),
            "one load at a time"
        );
        log.land(g, Ok(page(0, &["a", "b"], Some("0a0b"))));
        assert_eq!(log.phase, Phase::Ready);
        assert_eq!(log.more(), Some("0a0b"));
        let (g, after) = log.begin(Source::Manual, Some("0a0b".into())).unwrap();
        assert_eq!(after.as_deref(), Some("0a0b"));
        log.land(g, Ok(page(0, &["b", "c"], None)));
        let keys: Vec<&str> = log.cases.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, ["a", "b", "c"], "appended without the repeat");
        assert_eq!(log.more(), None);
        // Automatic cases replace the list and only say more exist.
        let (g, after) = log.begin(Source::Automatic, Some("ff".into())).unwrap();
        assert_eq!(after, None, "automatic cases have no cursor");
        log.land(g, Ok(page(0, &[], Some("ff"))));
        assert!(log.cases.is_empty() && log.automatic_more && !log.empty());
        // Refusals.
        let (g, _) = log.begin(Source::Manual, None).unwrap();
        log.land(g, Ok(page(2, &["x"], None)));
        assert_eq!(log.phase, Phase::Denied);
        let (g, _) = log.begin(Source::Manual, None).unwrap();
        log.land(g, Ok(page(5, &[], None)));
        assert_eq!(log.phase, Phase::Unavailable);
        let (g, _) = log.begin(Source::Manual, None).unwrap();
        log.land(g, Err(ClientError::Sync("E_NETWORK".into())));
        assert_eq!(log.phase, Phase::Error);
        // A stale answer, and another community.
        let (g, _) = log.begin(Source::Manual, None).unwrap();
        log.show(CommunityId([8; 16]));
        log.land(g, Ok(page(0, &["late"], None)));
        assert_eq!(log.phase, Phase::Idle);
        assert!(log.cases.is_empty());
        // The cap.
        let (g, _) = log.begin(Source::Manual, None).unwrap();
        let many: Vec<String> = (0..120).map(|n| format!("k{n}")).collect();
        let keys: Vec<&str> = many.iter().map(String::as_str).collect();
        log.land(g, Ok(page(0, &keys, Some("aa"))));
        assert_eq!(log.cases.len(), MAX_DISPLAY_CASES);
        assert_eq!(log.more(), None, "no more past the cap");
    }
}
