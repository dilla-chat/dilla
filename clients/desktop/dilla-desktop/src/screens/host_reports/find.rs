//! What the page says of a report, from the report itself and what this device knows. Nothing here draws or asks.
//!
//! The words of a message show by themselves only when this device holds the message and shows it in its conversation. In
//! every other case they wait for a press, with why ([`Words::of`]).

use std::sync::Arc;

use dilla_client::features::reports::{
    Finding, Held, REPORT_CHANGED, Report, ReportStatus, Reported, Reporter,
};
use dilla_client::features::server_admin::AdminError;
use dilla_client::state::messages::FileState;
use dilla_client::state::{AppState, ChannelId, CommunityId, UserId};

use crate::screens::messages::body::copy_text;
use crate::screens::messages::markdown::Body;
use crate::screens::messages::previews::clean;
use crate::screens::messages::report::grouped;
use crate::screens::timeline::foreign_parts;
use crate::strings::{t, tf};

/// The longest a name shows, in bytes.
const NAME_MAX: usize = 200;

/// A name from the host or from another person, on one line and without the characters that turn or hide text.
pub fn name(raw: &str) -> String {
    clean(raw, NAME_MAX)
}

/// How much of a reported message the page shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Words {
    Shown,
    /// They show when asked for.
    Ask(Why),
    /// Asked for.
    Revealed(Why),
}

/// Why the words do not show by themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    Removed,
    /// It shows, and reads differently now.
    Edited,
    /// This device has something else there.
    Differs,
    /// What was removed is being read, or nothing was looked up yet.
    Waiting,
    /// What was removed could not be read.
    Unchecked,
    /// This device does not hold the message, and knows of no removal.
    NotHeld,
    /// This device is not in the conversation.
    Elsewhere,
    /// What came with the report is not what the host recorded for that place, whatever this device has there.
    Mismatch,
    /// The host did not look at what came with the report, so it may be anything.
    NotChecked,
}

impl Why {
    /// In place of the words, until they are asked for.
    pub fn hides(self) -> &'static str {
        match self {
            Self::Edited => t("hostReports.message.edited.hidden"),
            Self::Elsewhere => t("hostReports.message.elsewhere.hidden"),
            why => why.said(),
        }
    }

    /// What the button that shows them is called.
    pub fn show(self) -> &'static str {
        t(match self {
            Self::Edited => "hostReports.message.showEarlier",
            Self::Elsewhere => "hostReports.message.showReported",
            _ => "hostReports.message.show",
        })
    }

    /// Above the words once they were asked for.
    pub fn said(self) -> &'static str {
        t(match self {
            Self::Removed => "hostReports.message.removed",
            Self::Edited => "hostReports.message.edited",
            Self::Differs => "hostReports.message.differs",
            Self::Waiting => "hostReports.message.waiting",
            Self::Unchecked => "hostReports.message.unchecked",
            Self::NotHeld => "hostReports.message.notHeld",
            Self::Elsewhere => "hostReports.message.elsewhere",
            Self::Mismatch => "hostReports.message.mismatch",
            Self::NotChecked => "hostReports.message.notChecked",
        })
    }

    /// In a row of the list.
    pub fn in_row(self) -> &'static str {
        t(match self {
            Self::Removed => "hostReports.row.removed",
            Self::Edited => "hostReports.row.edited",
            Self::Differs => "hostReports.row.differs",
            Self::Waiting => "hostReports.row.waiting",
            Self::Unchecked => "hostReports.row.unchecked",
            Self::NotHeld => "hostReports.row.notHeld",
            Self::Elsewhere => "hostReports.row.elsewhere",
            Self::Mismatch => "hostReports.row.mismatch",
            Self::NotChecked => "hostReports.row.notChecked",
        })
    }
}

impl Words {
    /// The one rule, for an open report and a closed one.
    pub fn of(finding: Finding, held: Option<Held>, asked: bool) -> Self {
        let why = match held {
            _ if names_only(finding) => Why::Mismatch,
            Some(Held::Shown { .. }) if was_sent(finding) => return Self::Shown,
            Some(Held::Shown { .. }) => Why::NotChecked,
            Some(Held::Edited { .. }) => Why::Edited,
            Some(Held::Differs { .. }) => Why::Differs,
            Some(Held::Removed { .. }) => Why::Removed,
            Some(Held::NotHeld { .. }) => Why::NotHeld,
            Some(Held::NotInConversation) => Why::Elsewhere,
            Some(Held::Unchecked { .. }) => Why::Unchecked,
            Some(Held::Waiting { .. }) | None => Why::Waiting,
        };
        match asked {
            true => Self::Revealed(why),
            false => Self::Ask(why),
        }
    }

    /// The message itself is on the page: its text, its files and its previews.
    pub fn show(self) -> bool {
        matches!(self, Self::Shown | Self::Revealed(_))
    }
}

/// What keeps some of the `n` files of a message that shows off the page, in sentences: a moderator may have removed them
/// one by one.
pub fn files_kept_back(held: Option<Held>, n: usize) -> Vec<String> {
    let Some(files) = held.and_then(Held::files) else {
        return Vec::new();
    };
    let count = |which: &[FileState]| (0..n).filter(|i| which.contains(&files.state(*i))).count();
    let removed = match count(&[FileState::Removed, FileState::RemovalUnchecked]) {
        0 => None,
        1 => Some(t("hostReports.files.removed.one").to_owned()),
        n => Some(tf("hostReports.files.removed", &[("n", &n.to_string())])),
    };
    let doubt = [
        (FileState::Waiting, "hostReports.files.waiting"),
        (FileState::Unchecked, "hostReports.files.unchecked"),
    ];
    let doubt = doubt.into_iter().filter(|(state, _)| count(&[*state]) > 0);
    removed
        .into_iter()
        .chain(doubt.map(|(_, words)| t(words).to_owned()))
        .collect()
}

/// Whether file `place` of a message on the page is there too: by the same rule as the message. `asked`: the files were
/// asked for, by a press of their own. Where nothing is known of the files, they come with the words.
pub fn file_shows(held: Option<Held>, asked: bool, place: usize) -> bool {
    let state = held.and_then(Held::files).map(|f| f.state(place));
    asked || state.is_none_or(|s| s == FileState::Present)
}

/// The name this device has for `user`.
fn known(state: &AppState, user: UserId) -> Option<String> {
    if state.account.user_id == Some(user) {
        return Some(state.account.username.clone());
    }
    let member = state.members.values().flatten().find(|m| m.user_id == user);
    if let Some(m) = member {
        let shown = [&m.display, &m.username]
            .into_iter()
            .find(|n| !n.is_empty());
        return shown.cloned();
    }
    // Somebody known from a direct message only: its name is theirs.
    let own = state.account.user_id;
    state
        .dms
        .all()
        .iter()
        .find(|d| {
            d.members.contains(&user) && d.members.iter().all(|m| *m == user || Some(*m) == own)
        })
        .map(|d| crate::screens::dms::names::dm_title(state, d))
        .filter(|n| !n.is_empty())
}

/// Who filed it. Only somebody whose account is gone has left; one this device cannot name is not called gone.
pub fn reporter(report: &Report, state: &AppState) -> String {
    let named = match &report.reporter {
        Reporter::Named(n) => Some(n.clone()),
        Reporter::Known(user) => known(state, *user),
        Reporter::Left => return t("hostReports.left").to_owned(),
        Reporter::Unknown => None,
    };
    named
        .map(|n| name(&n))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| t("hostReports.unknown").to_owned())
}

/// The ids in the report are its sender's own choice: the host has something else at that place.
pub fn names_only(finding: Finding) -> bool {
    finding == Finding::CommitmentMismatch
}

/// The host compared what came with the report with what was sent, and found it the same. It looks at its key after that.
fn was_sent(finding: Finding) -> bool {
    match finding {
        Finding::Verified
        | Finding::KeyUnavailable
        | Finding::KeyUnknown
        | Finding::TagMismatch => true,
        Finding::CommitmentMismatch
        | Finding::NoCommitmentStored
        | Finding::EnvelopeMalformed
        | Finding::Other => false,
    }
}

pub fn confirmed(finding: Finding) -> bool {
    finding == Finding::Verified
}

/// The sentence under the finding's tag. One this app does not know says that the host could not check.
pub fn finding(finding: Finding) -> &'static str {
    t(match finding {
        Finding::Verified => "hostReports.finding.verified",
        Finding::CommitmentMismatch => "hostReports.finding.mismatch",
        Finding::KeyUnavailable | Finding::Other => "hostReports.finding.keyGone",
        Finding::NoCommitmentStored => "hostReports.finding.noRecord",
        Finding::KeyUnknown => "hostReports.finding.keyUnknown",
        Finding::EnvelopeMalformed => "hostReports.finding.malformed",
        Finding::TagMismatch => "hostReports.finding.mark",
    })
}

pub fn status(status: ReportStatus) -> &'static str {
    t(match status {
        ReportStatus::Open => "hostReports.status.open",
        ReportStatus::Resolved => "hostReports.status.resolved",
        ReportStatus::Dismissed => "hostReports.status.dismissed",
        ReportStatus::Other => "hostReports.status.other",
    })
}

/// A piece of a sentence, bold or not.
#[derive(Clone, PartialEq, Eq)]
pub struct Piece {
    pub text: String,
    pub bold: bool,
}

pub fn plain(text: impl Into<String>) -> Piece {
    Piece {
        text: text.into(),
        bold: false,
    }
}

pub fn bold(text: impl Into<String>) -> Piece {
    Piece {
        text: text.into(),
        bold: true,
    }
}

/// The string `key` with each `{name}` as the pieces given for it.
pub fn fill(key: &str, values: &[(&str, Vec<Piece>)]) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut rest = t(key);
    while let Some(open) = rest.find('{') {
        let Some(len) = rest[open..].find('}') else {
            break;
        };
        if open > 0 {
            out.push(plain(&rest[..open]));
        }
        let named = &rest[open + 1..open + len];
        if let Some((_, v)) = values.iter().find(|(k, _)| *k == named) {
            out.extend(v.iter().cloned());
        }
        rest = &rest[open + len + 1..];
    }
    if !rest.is_empty() {
        out.push(plain(rest));
    }
    out
}

/// The words of `pieces`, as a screen reader reads them.
pub fn read(pieces: &[Piece]) -> String {
    pieces.iter().map(|p| p.text.as_str()).collect()
}

/// The server a conversation of this device is in; `None` for a direct message.
pub fn community_of(state: &AppState, held: Option<Held>) -> Option<CommunityId> {
    let channel = held.and_then(channel_here)?;
    state.channel(channel).map(|c| c.community_id)
}

/// The conversation, when this device is in it.
pub fn channel_here(held: Held) -> Option<ChannelId> {
    match held {
        Held::NotInConversation => None,
        Held::Shown { channel, .. }
        | Held::Edited { channel, .. }
        | Held::Differs { channel }
        | Held::Removed { channel }
        | Held::NotHeld { channel } => Some(channel),
        Held::Waiting { channel } | Held::Unchecked { channel } => channel,
    }
}

/// "#general in Midgard Crew".
fn in_server(channel: &str, server: &str) -> Vec<Piece> {
    fill(
        "hostReports.where.named",
        &[
            ("place", vec![bold(format!("#{}", name(channel)))]),
            ("server", vec![bold(name(server))]),
        ],
    )
}

/// What this device calls the conversation it is in.
fn named_here(state: &AppState, held: Option<Held>) -> Option<Vec<Piece>> {
    let channel = held.and_then(channel_here)?;
    if state.dms.get(channel).is_some() {
        return Some(vec![plain(t("hostReports.where.dm"))]);
    }
    let c = state.channel(channel)?;
    let server = state.communities.iter().find(|s| s.id == c.community_id)?;
    Some(in_server(&c.name, &server.name))
}

/// Where the message was written: in the host's words when it gives them, else in this device's own, else by number.
pub fn place(report: &Report, held: Option<Held>, state: &AppState) -> Vec<Piece> {
    let author = report.author.as_deref().map(name);
    if let Some(p) = &report.place {
        let mut out = in_server(&p.channel, &p.community);
        if let Some(author) = author {
            out.push(plain(" · "));
            out.extend(fill(
                "hostReports.where.author",
                &[("name", vec![bold(author)])],
            ));
        }
        if matches!(held, Some(Held::NotInConversation)) {
            out.push(plain(". "));
            out.push(plain(t("hostReports.where.notIn")));
        }
        return out;
    }
    let numbers = tf(
        "hostReports.where.numbers",
        &[
            ("id", &report.group.hex()[..8]),
            (
                "n",
                &grouped(usize::try_from(report.seq).unwrap_or(usize::MAX)),
            ),
        ],
    );
    let mut out = vec![plain(numbers), plain(" ")];
    match named_here(state, held) {
        Some(here) => out.extend(fill("hostReports.where.here", &[("place", here)])),
        None if matches!(held, Some(Held::NotInConversation)) => {
            out.push(plain(t("hostReports.where.elsewhere")));
        }
        // In a conversation that this device has no name for, or nobody can tell yet.
        None => {
            out.pop();
        }
    }
    out.push(plain(" "));
    match author {
        Some(author) => {
            // The numbers end a sentence, so the author's begins one.
            let mut by = fill("hostReports.where.author", &[("name", vec![bold(author)])]);
            if let Some(first) = by.first_mut() {
                first.text = capital(&first.text);
            }
            out.extend(by);
            out.push(plain("."));
        }
        None => out.push(plain(t("hostReports.where.noAuthor"))),
    }
    out
}

fn capital(words: &str) -> String {
    let mut chars = words.chars();
    chars.next().map_or_else(String::new, |c| {
        c.to_uppercase().chain(chars).collect::<String>()
    })
}

/// What the reported message hangs on that did not come with it.
pub fn context(m: &Reported) -> Option<&'static str> {
    Some(t(match (m.answers, m.thread.is_some()) {
        (true, true) => "hostReports.context.both",
        (true, false) => "hostReports.context.answers",
        (false, true) => "hostReports.context.thread",
        (false, false) => return None,
    }))
}

/// "2 files, 1 link".
pub fn extras(m: &Reported) -> String {
    let count = |n: usize, one: &str, many: &str| match n {
        0 => None,
        1 => Some(t(one).to_owned()),
        n => Some(tf(many, &[("n", &n.to_string())])),
    };
    [
        count(
            m.files.len(),
            "hostReports.row.file",
            "hostReports.row.files",
        ),
        count(
            m.previews.len(),
            "hostReports.row.link",
            "hostReports.row.links",
        ),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ")
}

/// Why a file did not open. `here` says whether this device is in the conversation: of one it is not in, the host hands
/// nothing over, and does not say what it has.
pub fn file_failure(code: &str, here: bool) -> &'static str {
    match code {
        "E_ATTACHMENT_MISSING" | "E_FORBIDDEN" | "E_NOT_FOUND" if !here => {
            t("hostReports.file.elsewhere")
        }
        "E_ATTACHMENT_MISSING" => t("hostReports.file.gone"),
        _ => crate::screens::attachments::file_failure(code),
    }
}

/// Why a change was not saved. Only an answer that says so, or a request that never left, is called "still open"; after
/// anything else the host may have taken it.
pub fn change_failure(e: &AdminError, to: ReportStatus) -> &'static str {
    let sure = match e.status {
        0 => matches!(
            e.code.as_str(),
            "E_NETWORK" | "E_FRAME_LIMIT" | "E_INVALID_REQUEST"
        ),
        s => (400..500).contains(&s) && s != 429,
    };
    t(match to {
        _ if e.code == REPORT_CHANGED => "hostReports.error.changed",
        ReportStatus::Open if e.status_is(409) => "hostReports.error.another",
        _ if !sure => "hostReports.error.unsure",
        ReportStatus::Open => "hostReports.error.closed",
        _ => "hostReports.error.open",
    })
}

/// The report has the status that the person chose, and whose choice that was cannot be told: nor what became of the note.
pub fn note_unsure(status: ReportStatus) -> &'static str {
    t(match status {
        ReportStatus::Open => "hostReports.error.noteUnsure.open",
        ReportStatus::Resolved => "hostReports.error.noteUnsure.resolved",
        ReportStatus::Dismissed | ReportStatus::Other => "hostReports.error.noteUnsure.dismissed",
    })
}

/// What became of a report before the person's own choice reached it.
pub fn already(status: ReportStatus) -> &'static str {
    t(match status {
        ReportStatus::Open => "hostReports.error.already.open",
        ReportStatus::Resolved => "hostReports.error.already.resolved",
        ReportStatus::Dismissed => "hostReports.error.already.dismissed",
        ReportStatus::Other => "hostReports.error.changed",
    })
}

/// The message's text as parts to draw. Names are only of the server it was written in, when this device is there.
pub fn parts_of(body: &str, held: Option<Held>, state: &Arc<AppState>) -> Vec<Body> {
    foreign_parts(state, community_of(state, held), body)
}

/// The message's text in one piece, what its author hid still hidden.
pub fn text_of(body: &str, held: Option<Held>, state: &Arc<AppState>) -> String {
    copy_text(&parts_of(body, held, state))
}

#[cfg(test)]
mod tests {
    use dilla_client::features::reports::HeldFiles;
    use dilla_client::state::{GroupId, ReportId};

    use super::*;

    const HERE: ChannelId = ChannelId([7; 16]);

    fn report(reporter: Reporter) -> Report {
        Report {
            id: ReportId([1; 16]),
            reporter,
            group: GroupId([0xab; 16]),
            seq: 1907,
            message: None,
            finding: Finding::Verified,
            status: ReportStatus::Open,
            created: 0,
            author: None,
            channel: None,
            place: None,
        }
    }

    /// Every case there is: which words show by themselves, and which wait for a press.
    #[test]
    fn only_a_message_this_device_shows_needs_no_press() {
        let channel = HERE;
        let shown = Held::Shown {
            channel,
            seq: 1,
            thread: None,
            files: Default::default(),
        };
        let edited = Held::Edited {
            channel,
            seq: 1,
            thread: None,
            files: Default::default(),
        };
        let known = Some(channel);
        let cases = [
            (Some(shown), None),
            (Some(edited), Some(Why::Edited)),
            (Some(Held::Differs { channel }), Some(Why::Differs)),
            (Some(Held::Removed { channel }), Some(Why::Removed)),
            (Some(Held::NotHeld { channel }), Some(Why::NotHeld)),
            (Some(Held::NotInConversation), Some(Why::Elsewhere)),
            (Some(Held::Waiting { channel: known }), Some(Why::Waiting)),
            (Some(Held::Waiting { channel: None }), Some(Why::Waiting)),
            (
                Some(Held::Unchecked { channel: known }),
                Some(Why::Unchecked),
            ),
            (
                Some(Held::Unchecked { channel: None }),
                Some(Why::Unchecked),
            ),
            (None, Some(Why::Waiting)),
        ];
        let findings = [
            Finding::Verified,
            Finding::CommitmentMismatch,
            Finding::KeyUnavailable,
            Finding::NoCommitmentStored,
            Finding::KeyUnknown,
            Finding::EnvelopeMalformed,
            Finding::TagMismatch,
            Finding::Other,
        ];
        for finding in findings {
            for (held, why) in cases {
                let why = match finding {
                    Finding::CommitmentMismatch => Some(Why::Mismatch),
                    // The host looked at nothing: what came with the report may be anything.
                    Finding::NoCommitmentStored | Finding::EnvelopeMalformed | Finding::Other => {
                        why.or(Some(Why::NotChecked))
                    }
                    Finding::Verified
                    | Finding::KeyUnavailable
                    | Finding::KeyUnknown
                    | Finding::TagMismatch => why,
                };
                let words = |asked| Words::of(finding, held, asked);
                assert_eq!(words(false).show(), why.is_none(), "{finding:?} {held:?}");
                assert_eq!(words(false), why.map_or(Words::Shown, Words::Ask));
                assert_eq!(words(true), why.map_or(Words::Shown, Words::Revealed));
            }
        }
    }

    /// A file goes by the message's rule: it shows by itself only when this device knows that nobody removed it.
    #[test]
    fn a_file_that_was_removed_waits_for_a_press() {
        use FileState::*;
        let held = |files: &[FileState]| {
            Some(Held::Shown {
                channel: HERE,
                seq: 1,
                thread: None,
                files: HeldFiles::new(files.iter().copied()),
            })
        };
        let said = |files: &[FileState]| files_kept_back(held(files), files.len());
        let gone = "1 file was removed since.";
        let waits = "Dilla is checking whether the files were removed since.";
        let unsure = "Dilla could not check whether the files were removed since.";
        assert!(said(&[Present; 3]).is_empty());
        assert_eq!(said(&[Present, Removed]), [gone]);
        assert_eq!(
            said(&[RemovalUnchecked, Removed, Present]),
            ["2 files were removed since."]
        );
        assert_eq!(said(&[Waiting, Removed, Waiting]), [gone, waits]);
        assert_eq!(said(&[Unchecked]), [unsure]);
        for state in [Present, Removed, RemovalUnchecked, Waiting, Unchecked] {
            let of = |asked| file_shows(held(&[state]), asked, 0);
            assert_eq!(of(false), state == Present, "{state:?}");
            assert!(of(true), "{state:?}");
        }
        // Of a message that waits as a whole the press shows the files too.
        assert!(files_kept_back(Some(Held::NotInConversation), 2).is_empty());
        assert!(file_shows(Some(Held::NotInConversation), true, 0));
    }

    #[test]
    fn a_reporter_is_gone_only_when_their_account_is() {
        let state = AppState::default();
        let who = |r| reporter(&report(r), &state);
        let user = UserId([3; 16]);
        assert_eq!(who(Reporter::Left), "someone who has left");
        assert_eq!(who(Reporter::Unknown), who(Reporter::Known(user)));
        assert_ne!(who(Reporter::Unknown), who(Reporter::Left));
        assert_eq!(who(Reporter::Named("\u{202e}Mira\n".into())), "Mira");
        assert_eq!(
            who(Reporter::Named("\u{200b}".into())),
            who(Reporter::Unknown)
        );
    }

    #[test]
    fn a_name_with_braces_fills_nothing() {
        let said = fill("hostReports.reportedBy", &[("name", vec![bold("{name}")])]);
        assert!(read(&said).ends_with("{name}"));
    }

    #[test]
    fn a_change_is_called_unsaved_only_when_that_is_sure() {
        let failed = |status, code: &str, to| {
            let e = AdminError {
                status,
                code: code.to_owned(),
            };
            change_failure(&e, to)
        };
        let (open, resolved) = (ReportStatus::Open, ReportStatus::Resolved);
        assert_eq!(
            failed(0, "E_NETWORK", resolved),
            t("hostReports.error.open")
        );
        assert_eq!(
            failed(400, "E_INVALID_REQUEST", open),
            t("hostReports.error.closed")
        );
        assert_eq!(
            failed(409, "E_CONFLICT", open),
            t("hostReports.error.another")
        );
        for to in [open, resolved] {
            assert_eq!(
                failed(409, REPORT_CHANGED, to),
                t("hostReports.error.changed")
            );
        }
        for (status, code) in [(0, "E_CLOSED"), (429, "E_RATE"), (500, "E_INTERNAL")] {
            assert_eq!(
                failed(status, code, resolved),
                t("hostReports.error.unsure")
            );
        }
    }

    #[test]
    fn what_a_file_failed_with_is_said_by_where_this_device_is() {
        assert_eq!(
            file_failure("E_ATTACHMENT_MISSING", true),
            t("hostReports.file.gone")
        );
        for code in ["E_ATTACHMENT_MISSING", "E_FORBIDDEN", "E_NOT_FOUND"] {
            assert_eq!(file_failure(code, false), t("hostReports.file.elsewhere"));
        }
        for here in [true, false] {
            assert_eq!(
                file_failure("E_NETWORK", here),
                t("shell.attachment.failed")
            );
        }
    }
}
