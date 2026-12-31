//! The messages facet of a fixture: `AppState::messages`, from the messages' `pinned` flag, the stored positions a
//! live client would hold, and who is typing (Task 34). Owned by Task 9; no other file maps it.

use dilla_client::features::notify::{EXCERPT_CHARS, excerpt};
use dilla_client::state::bot::{BotCatalogView, BotStatus, BotStatusState};
use dilla_client::state::bot_admin::{ModerationCase, ModerationPage};
use dilla_client::state::messages::{Attachment, FileState, KeptFiles, PinnedItem, Typer};
use dilla_client::state::{AppState, ChannelId, DividerKey, MessageId, UserId};
use dilla_client::testing::spec::WorldSpec;

use std::cell::Cell;
use std::rc::Rc;

use dilla_client::features::reports::{Filing, Shown, UnsureReports};
use dilla_client::testing::spec::{AttachmentSpec, ReportSpec};

use super::Ids;
use crate::screens::members::modlog::{Source, TestPages, set_fixture_pages};
use crate::screens::messages::report::{Answer, Filer, set_test_filer};
use crate::screens::messages::ui::{TestEnd, set_test_end};
use dilla_client::features::moderation::{Evidence, Refusal, Removal, RemovalOutcome};

/// Takes a drawn world's reports: they end as the world says. The number counts the presses.
struct FixtureFiler(ReportSpec, Cell<usize>, Rc<UnsureReports>);

impl Filer for FixtureFiler {
    fn file(&self, _: ChannelId, _: u64, shown: Shown) -> Answer<Filing> {
        let (unsure, msg) = (self.2.clone(), shown.msg);
        let before = unsure.begin(msg);
        let nth = self.1.replace(self.1.get() + 1);
        let how = self.0.ends.as_deref().map(|names| {
            let mut left = names.split(' ');
            let name = left.clone().nth(nth).or_else(|| left.next_back());
            let name = name.unwrap_or_default();
            use Filing::*;
            let all = [
                Sent,
                SentPart,
                SentRestUnknown,
                NotTaken,
                Changed,
                TooLate,
                Offline,
                Unknown,
            ];
            let named = all.into_iter().find(|f| format!("{f:?}") == name);
            named.unwrap_or_else(|| panic!("no report ends as {name}"))
        });
        Box::pin(async move {
            match how {
                Some(how) => {
                    unsure.end(msg, before, how);
                    how
                }
                None => std::future::pending().await,
            }
        })
    }

    fn reported_at(&self, _: ChannelId, _: u64) -> Answer<Option<u64>> {
        Box::pin(std::future::ready(self.0.earlier))
    }

    fn may_have_arrived(&self, msg: MessageId) -> bool {
        self.2.holds(msg)
    }
}

/// Reports in `world`, if it says how they end.
pub(crate) fn serve(world: &WorldSpec) {
    set_test_end(world.removal.as_deref().map(|end| {
        use Evidence::*;
        let proof = [7; 16];
        let all = [Accepted, Pending, Rejected, NoBot, Unknown];
        let named = all.into_iter().find(|e| format!("{e:?}") == end);
        if end == "Sending" {
            return TestEnd::Accepted;
        }
        let ends = |removal, evidence| RemovalOutcome {
            removal,
            proof_request_id: proof,
            evidence_request_id: None,
            evidence,
        };
        if end == "InTurn" {
            let [odd, even] = [Pending, Unknown].map(|e| ends(Removal::Accepted, e));
            return TestEnd::InTurn(odd, even);
        }
        let (removal, evidence) = match (end, named) {
            ("NoLog", _) => (Removal::Accepted, NoBot),
            ("Unconfirmed", _) => (Removal::Unknown, Unknown),
            ("Kept", _) => (Removal::Accepted, Accepted),
            ("Changed", _) => (Removal::Rejected(Refusal::Changed), Unknown),
            ("Refused", _) => (Removal::Rejected(Refusal::NotAllowed), Unknown),
            ("ShownElsewhere", _) => (Removal::Rejected(Refusal::ShownElsewhere), Unknown),
            (_, Some(evidence)) => (Removal::Accepted, evidence),
            _ => panic!("no removal ends as {end}"),
        };
        TestEnd::Answered(ends(removal, evidence))
    }));
    if let Some(report) = world.report.clone() {
        set_test_filer(Some(Rc::new(FixtureFiler(
            report,
            Cell::new(0),
            Rc::default(),
        ))));
    }
}

/// The reason of a deleted row, by who deleted it.
pub(super) fn removed_by(who: Option<&str>) -> &'static str {
    use dilla_client::state::messages::{REMOVAL_UNVERIFIED, REMOVED_BY_MODERATOR};
    match who {
        None => "",
        Some("moderator") => REMOVED_BY_MODERATOR,
        Some("unchecked") => REMOVAL_UNVERIFIED,
        Some(who) => panic!("no message is deleted by {who}"),
    }
}

/// The moderation log's manual cases, newest first, as the Bot answers them.
fn cases(world: &WorldSpec, now: u64) -> Option<TestPages> {
    let rows = world
        .cases
        .iter()
        .zip(1..)
        .map(|(reason, n)| ModerationCase {
            key: format!("case-{n}"),
            channel_id: String::new(),
            actor_id: String::new(),
            message_id: String::new(),
            revision: String::new(),
            reason: reason.clone(),
            action: "remove".into(),
            excerpt: String::new(),
            received_at: (now - 60 * n).to_string(),
        });
    let rows: Vec<_> = rows.collect();
    (!rows.is_empty()).then(|| -> TestPages {
        Rc::new(move |source, _| {
            Ok(ModerationPage {
                status: 0,
                cases: if source == Source::Manual {
                    rows.clone()
                } else {
                    Vec::new()
                },
                voice: Vec::new(),
                next_cursor: None,
            })
        })
    })
}

/// A file of a message, as a client holds one that is there or gone.
pub(super) fn file(index: u32, spec: &AttachmentSpec) -> Attachment {
    let gone = spec.gone.as_deref().map(|how| match how {
        "removed" => FileState::Removed,
        "unchecked" => FileState::RemovalUnchecked,
        "hidden" => FileState::Unchecked,
        "checking" => FileState::Waiting,
        how => panic!("no file is gone as {how}"),
    });
    let there = Attachment {
        index,
        size: spec.size,
        mime: spec.mime.clone(),
        name: spec.name.clone(),
        state: FileState::Present,
    };
    match gone {
        Some(state) => Attachment {
            size: 0,
            name: String::new(),
            state,
            ..there
        },
        None => there,
    }
}

/// How long a typing row lives past the frozen clock: a signal's own relay window (10 s, L-HTTP-96), so the row is on
/// screen for the whole frame, as the web's is for the frame it is shot in.
const TYPING_HOLD_MS: u64 = 10_000;

/// Gives every readable message of every timeline the seq a stored row has (its place, from 1: what the toolbar, the edit
/// shortcut and slow mode need), lists each channel's pinned messages for the pins dialog, and holds the people the world
/// has typing (`now` is the frame's clock, unix seconds).
pub(super) fn apply(world: &WorldSpec, viewer: &str, ids: Ids<'_>, now: u64, state: &mut AppState) {
    let _ = viewer;
    set_fixture_pages(cases(world, now));
    let mut pins = Vec::new();
    for (channel, timeline) in &mut state.timelines {
        let mut list = Vec::new();
        for (n, item) in timeline.items.iter_mut().enumerate() {
            if item.seq.is_none() {
                item.seq = Some(n as u64 + 1);
            }
            if item.pinned
                && let Some(msg_id) = item.msg_id
            {
                list.push(PinnedItem {
                    msg_id,
                    seq: item.seq.unwrap_or(0),
                    sender_user: item.sender_user,
                    excerpt: excerpt(&item.body, EXCERPT_CHARS),
                    pinned_by: item.sender_user.unwrap_or(UserId([0; 16])),
                    pinned_seq: item.seq.unwrap_or(0),
                    ts: item.ts,
                    thread_root: None,
                });
            }
        }
        pins.push((*channel, list));
    }
    state.messages.pins.extend(pins);
    match world.removal.as_deref() {
        Some("NoLog" | "Unconfirmed") => {
            let absent = BotCatalogView {
                revision: 1,
                commands: Vec::new(),
                status: BotStatus {
                    state: BotStatusState::Absent,
                    since: None,
                },
                bot_channels: None,
                bot_user: None,
                fingerprint: None,
            };
            let servers = state.communities.iter().map(|c| (c.id, absent.clone()));
            state.bot.catalogs = servers.collect();
        }
        // Of the last message with files, some stay.
        Some("Kept") => {
            let with_files = state.timelines.iter().flat_map(|(channel, t)| {
                let files = t.items.iter().filter(|i| !i.attachments.is_empty());
                files.filter_map(|i| Some((*channel, i.seq?)))
            });
            state.messages.files_kept = with_files
                .last()
                .into_iter()
                .map(|(channel, seq)| KeptFiles {
                    channel,
                    seq,
                    shown_elsewhere: true,
                    anothers: true,
                })
                .collect();
        }
        _ => {}
    }
    let withholds = world.report.as_ref().is_some_and(|r| r.withholds);
    let features = u64::from(withholds) | u64::from(world.file_removals) << 1;
    state.reports.features = dilla_client::state::reports::Features::from_bits(features);
    // The people the viewer blocked on this device.
    state
        .blocked
        .extend(world.blocked.iter().map(|p| ids.user(p)));
    // The channel's read marker as the view opened with it: the "new messages" divider sits after the message `after`. A
    // thread's marker is the threads facet's.
    for r in world.read.iter().filter(|r| r.thread.is_none()) {
        let channel = match r.channel.strip_prefix("dm/") {
            Some(dm) => ChannelId(ids.of("dm", dm)),
            None => ids.channel(&r.channel),
        };
        let seq = state
            .timelines
            .get(&channel)
            .and_then(|t| t.items.iter().find(|i| i.key == r.after))
            .and_then(|i| i.seq);
        if let Some(seq) = seq {
            state.dividers.insert(
                DividerKey {
                    channel,
                    thread: None,
                },
                seq,
            );
        }
    }
    for t in &world.typing {
        let channel = match t.channel.strip_prefix("dm/") {
            Some(dm) => ChannelId(ids.of("dm", dm)),
            None => ids.channel(&t.channel),
        };
        let Some(person) = world.people.iter().find(|p| p.id == t.person) else {
            continue;
        };
        // The name the client's roster gives (the worker's `nameOf`): the display name, else the username.
        let name = if person.display.is_empty() {
            person.username().to_owned()
        } else {
            person.display.clone()
        };
        state
            .messages
            .typing
            .entry(channel)
            .or_default()
            .push(Typer {
                user: ids.user(&t.person),
                name,
                expires_at_ms: now * 1000 + TYPING_HOLD_MS,
            });
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::fixture::Fixture;

    fn load(name: &str) -> Fixture {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../parity/fixtures")
            .join(name);
        Fixture::load(&path, None).unwrap()
    }

    /// Task 34: the world's typing people are rows of the open channel that outlast the frozen clock, named as the roster
    /// names them.
    #[test]
    fn the_worlds_typing_people_are_typing_rows_past_the_clock() {
        let f = load("messages/typing-several.json");
        let rows: Vec<_> = f.state.messages.typing.values().collect();
        assert_eq!(rows.len(), 1);
        let names: Vec<&str> = rows[0].iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Mira", "Björn"]);
        assert!(rows[0].iter().all(|r| r.expires_at_ms > f.now * 1000));
        assert!(
            load("messages/mention.json")
                .state
                .messages
                .typing
                .is_empty()
        );
    }
}
