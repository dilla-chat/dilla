//! The host's queue of a fixture ([`QueueSpec`]): a desk that answers from the world.

use std::cell::RefCell;
use std::rc::Rc;

use dilla_client::features::attachments::{Descriptor, Opened, fixture_picture};
use dilla_client::features::preview::LinkPreview;
use dilla_client::features::reports::{
    Finding, Held, Report, ReportPage, ReportStatus, Reported, ReportedFile, Reporter, Sought,
};
use dilla_client::features::server_admin::AdminError;
use dilla_client::state::{AppState, ChannelId, GroupId, MessageId, ReportId};
use dilla_client::testing::spec::{QueueSpec, QueuedSpec, WorldSpec};
use zeroize::Zeroizing;

use crate::screens::host_reports::{Desk, set_test_desk};
use crate::screens::messages::report::Answer;

const PAGE: usize = 100;

struct FixtureDesk {
    spec: QueueSpec,
    reports: RefCell<Vec<Report>>,
    held: Vec<Held>,
}

fn id(n: usize) -> ReportId {
    let mut bytes = [0x51; 16];
    bytes[8..].copy_from_slice(&(n as u64).to_be_bytes());
    ReportId(bytes)
}

fn report(n: usize, q: &QueuedSpec) -> Report {
    let file = |name: &String| {
        let name = name.split('|').next().unwrap_or_default();
        let (mime, size, sides) = match name.rsplit_once('.') {
            Some((_, "png")) => ("image/png", 1_258_291, Some((1600, 1200))),
            _ => ("text/plain", 39, None),
        };
        ReportedFile {
            file: Descriptor::fixture(name, mime, size, sides),
        }
    };
    let link = LinkPreview {
        url: "https://midgard.example/log".to_owned(),
        title: "Raid ledger, week 51".to_owned(),
        description: "Who took what, and who still owes the healers.".to_owned(),
        image: None,
    };
    let (author, place) = match q.place.clone() {
        Some([author, channel, community]) => (
            Some(author),
            Some(dilla_client::features::reports::Place { channel, community }),
        ),
        None => (None, None),
    };
    Report {
        id: id(n),
        reporter: q.by.clone().map_or(Reporter::Left, Reporter::Named),
        group: GroupId([0xbc; 16]),
        seq: 1907,
        message: q.body.clone().map(|body| Reported {
            msg: MessageId(id(n).0),
            body,
            files: q.files.iter().map(file).collect(),
            previews: q.link.then_some(link).into_iter().collect(),
            edit_of: None,
            answers: q.answers,
            thread: q.answers.then_some(MessageId([9; 16])),
            kind: 0,
            digest: [0; 32],
        }),
        finding: Finding::of(q.finding.as_deref().unwrap_or("verified")),
        status: ReportStatus::of(q.status),
        created: q.at,
        author,
        channel: None,
        place,
    }
}

fn failure(code: &str) -> AdminError {
    AdminError {
        status: match code {
            "E_FORBIDDEN" => 403,
            _ => 0,
        },
        code: code.to_owned(),
    }
}

/// What a call ends with: `yes`, the code it fails with, or never.
fn answer<T: 'static>(fails: Option<&String>, yes: T) -> Answer<Result<T, AdminError>> {
    match fails.map(String::as_str) {
        Some("wait") => Box::pin(std::future::pending()),
        Some(code) => {
            let e = failure(code);
            Box::pin(async move { Err(e) })
        }
        None => Box::pin(async move { Ok(yes) }),
    }
}

impl Desk for FixtureDesk {
    fn list(
        &self,
        asked: usize,
        before: Option<ReportId>,
    ) -> Answer<Result<ReportPage, AdminError>> {
        let all = self.reports.borrow();
        let from = before.map_or(0, |b| {
            all.iter()
                .position(|r| r.id == b)
                .map_or(all.len(), |i| i + 1)
        });
        let to = (from + asked.min(PAGE)).min(all.len());
        let page = ReportPage {
            reports: all[from..to].to_vec(),
            from_start: before.is_none(),
            more: to < all.len(),
            cap: usize::MAX,
        };
        answer(self.spec.fails.as_ref(), page)
    }

    fn look_up(&self, sought: Vec<(ReportId, Sought)>) -> Answer<Option<Vec<Held>>> {
        let held = sought
            .iter()
            .map(|(id, _)| {
                let n = u64::from_be_bytes(id.0[8..].try_into().unwrap_or_default());
                self.held[n as usize % self.held.len()]
            })
            .collect();
        Box::pin(async move { Some(held) })
    }

    fn set_status(
        &self,
        id: ReportId,
        _seen: ReportStatus,
        to: ReportStatus,
        _note: String,
    ) -> Answer<Result<(), AdminError>> {
        let fails = self.spec.changes_fail.as_ref();
        if fails.is_none()
            && let Some(r) = self.reports.borrow_mut().iter_mut().find(|r| r.id == id)
        {
            r.status = to;
        }
        answer(fails, ())
    }

    fn preview(&self, _file: &Descriptor) -> Option<Zeroizing<Vec<u8>>> {
        Some(Zeroizing::new(fixture_picture("report", 64, 48)))
    }

    fn open(&self, _channel: ChannelId, file: &Descriptor) -> Answer<Result<Opened, String>> {
        let named = self.spec.reports.iter().flat_map(|q| &q.files);
        let code = named
            .filter_map(|f| f.split_once('|'))
            .find(|(name, _)| *name == file.name)
            .map(|(_, code)| code.to_owned());
        let opened = Opened {
            bytes: Zeroizing::new(fixture_picture("report", 800, 600)),
            name: file.name.clone(),
            mime: file.mime.clone(),
        };
        Box::pin(async move { code.map_or(Ok(opened), Err) })
    }
}

/// The queue of `world`, if it has one.
pub(crate) fn serve(world: &WorldSpec, state: &AppState) {
    let Some(spec) = world.queue.clone() else {
        return;
    };
    let n = spec.times.unwrap_or(spec.reports.len());
    let reports = (0..n)
        .map(|i| report(i, &spec.reports[i % spec.reports.len()]))
        .collect();
    let named = |name: &String| {
        let found = state.channels.iter().find(|c| c.name == *name);
        found.unwrap_or_else(|| panic!("no channel {name}")).id
    };
    let held = spec
        .reports
        .iter()
        .map(|q| match &q.shown {
            None => Held::NotInConversation,
            Some(at) => {
                let channel = named(at);
                let (seq, thread, files) = (1, None, Default::default());
                match (q.removed, q.edited) {
                    (true, _) => Held::Removed { channel },
                    (_, true) => Held::Edited {
                        channel,
                        seq,
                        thread,
                        files,
                    },
                    _ => Held::Shown {
                        channel,
                        seq,
                        thread,
                        files,
                    },
                }
            }
        })
        .collect();
    set_test_desk(Some(Rc::new(FixtureDesk {
        spec,
        reports: RefCell::new(reports),
        held,
    })));
}
