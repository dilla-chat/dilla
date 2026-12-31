//! The settings on the Reports page, over a host whose answers the test gives.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

use dilla_client::features::attachments::{Descriptor, Opened};
use dilla_client::features::preview::LinkPreview;
use dilla_client::features::reports::{
    Finding, Held, HeldFiles, Report, ReportPage, ReportStatus, Reported, ReportedFile, Reporter,
    Sought,
};
use dilla_client::features::server_admin::AdminError;
pub use dilla_client::state::messages::FileState;
use dilla_client::state::{AppState, ChannelId, GroupId, MessageId, ReportId};
use dilla_desktop::router::{HostSection, UserSection};
use dilla_desktop::screens::host_reports::{self, Desk};
use dilla_desktop::screens::messages::report::Answer;
use dilla_desktop::screens::settings_host::{Dest, UserSettingsHost};
use dilla_desktop::screens::shell::Clock;
use dilla_desktop::slots::{SectionId, SlotCx};
use gpui::{Entity, TestAppContext, VisualTestContext};
use zeroize::Zeroizing;

pub use crate::settings_support::{COMMUNITY, click_node, managed_state, says, tree_now};

pub const REPORTS: SectionId = SectionId::Host(HostSection::Reports);
/// `#general` of Midgard ([`managed_state`]).
pub const GENERAL: ChannelId = ChannelId([7; 16]);
/// Fri 25 Dec 2026, 12:00 UTC.
pub const NOW: u64 = 1_798_200_000;

type Listing = Result<ReportPage, AdminError>;

/// The host and the device. What has no answer yet stays unanswered.
#[derive(Default)]
pub struct Fake {
    pub pages: RefCell<VecDeque<Listing>>,
    pub asked: RefCell<Vec<(usize, Option<ReportId>)>>,
    pub held: RefCell<HashMap<ReportId, Held>>,
    /// The ids each look-up was for: the message itself, of an edit its original.
    pub looked: RefCell<Vec<ReportId>>,
    pub changes: RefCell<VecDeque<Result<(), AdminError>>>,
    /// Of each change the report, the status it was decided on, the new one and the note.
    pub changed: RefCell<Vec<(ReportId, ReportStatus, ReportStatus, String)>>,
    pub files: RefCell<HashMap<String, Result<Vec<u8>, String>>>,
    pub opened: RefCell<Vec<(ChannelId, String)>>,
    /// The next file's answer waits for this.
    pub held_back: RefCell<Option<tokio::sync::oneshot::Receiver<()>>>,
}

impl Desk for Fake {
    fn list(&self, asked: usize, before: Option<ReportId>) -> Answer<Listing> {
        self.asked.borrow_mut().push((asked, before));
        match self.pages.borrow_mut().pop_front() {
            Some(page) => Box::pin(async move { page }),
            None => Box::pin(std::future::pending()),
        }
    }

    fn look_up(&self, sought: Vec<(ReportId, Sought)>) -> Answer<Option<Vec<Held>>> {
        let held = self.held.borrow();
        let all = sought
            .iter()
            .map(|(id, _)| held.get(id).copied().unwrap_or(Held::NotInConversation))
            .collect();
        self.looked
            .borrow_mut()
            .extend(sought.iter().map(|(id, _)| *id));
        Box::pin(async move { Some(all) })
    }

    fn set_status(
        &self,
        id: ReportId,
        seen: ReportStatus,
        to: ReportStatus,
        note: String,
    ) -> Answer<Result<(), AdminError>> {
        self.changed.borrow_mut().push((id, seen, to, note));
        match self.changes.borrow_mut().pop_front() {
            Some(answer) => Box::pin(async move { answer }),
            None => Box::pin(std::future::pending()),
        }
    }

    fn preview(&self, _file: &Descriptor) -> Option<Zeroizing<Vec<u8>>> {
        None
    }

    fn open(&self, channel: ChannelId, file: &Descriptor) -> Answer<Result<Opened, String>> {
        self.opened.borrow_mut().push((channel, file.name.clone()));
        let (name, mime) = (file.name.clone(), file.mime.clone());
        match self.files.borrow().get(&file.name).cloned() {
            Some(answer) => {
                let wait = self.held_back.borrow_mut().take();
                Box::pin(async move {
                    if let Some(wait) = wait {
                        let _ = wait.await;
                    }
                    answer.map(|bytes| Opened {
                        bytes: Zeroizing::new(bytes),
                        name,
                        mime,
                    })
                })
            }
            None => Box::pin(std::future::pending()),
        }
    }
}

pub fn failed(status: u16, code: &str) -> AdminError {
    AdminError {
        status,
        code: code.to_owned(),
    }
}

pub fn id(n: u8) -> ReportId {
    ReportId([n; 16])
}

/// Report `n`, of a message with the words `body`: filed `n` minutes ago.
pub fn report(n: u8, body: &str) -> Report {
    Report {
        id: id(n),
        reporter: Reporter::Named(format!("Reporter{n}")),
        group: GroupId([0xab; 16]),
        seq: 1900 + u64::from(n),
        message: Some(Reported {
            msg: MessageId([n; 16]),
            body: body.to_owned(),
            files: Vec::new(),
            previews: Vec::new(),
            edit_of: None,
            answers: false,
            thread: None,
            kind: 0,
            digest: [0; 32],
        }),
        finding: Finding::Verified,
        status: ReportStatus::Open,
        created: NOW - 60 * u64::from(n),
        author: None,
        channel: None,
        place: None,
    }
}

pub fn with_status(mut r: Report, status: ReportStatus) -> Report {
    r.status = status;
    r
}

pub fn with_files(mut r: Report, files: &[(&str, &str, u64)]) -> Report {
    let m = r.message.as_mut().expect("a message");
    m.files = files
        .iter()
        .map(|(name, mime, size)| ReportedFile {
            file: Descriptor::fixture(name, mime, *size, None),
        })
        .collect();
    r
}

pub fn with_preview(mut r: Report, title: &str) -> Report {
    let m = r.message.as_mut().expect("a message");
    m.previews.push(LinkPreview {
        url: "https://midgard.example/raids".to_owned(),
        title: title.to_owned(),
        description: String::new(),
        image: None,
    });
    r
}

/// All the host has.
pub fn whole(reports: Vec<Report>) -> Listing {
    Ok(ReportPage {
        reports,
        from_start: true,
        more: false,
        cap: usize::MAX,
    })
}

pub fn shown(seq: u64) -> Held {
    Held::Shown {
        channel: GENERAL,
        seq,
        thread: None,
        files: HeldFiles::default(),
    }
}

/// [`shown`] in place of report 1's message, its files as `files` says.
pub fn shown_with(files: &[FileState]) -> Held {
    Held::Shown {
        channel: GENERAL,
        seq: 1901,
        thread: None,
        files: HeldFiles::new(files.iter().copied()),
    }
}

/// A device that shows the messages of the first `n` reports, each at its place.
pub fn all_shown(fake: Fake, n: u8) -> Fake {
    let places = (1..=n).map(|n| (id(n), shown(1900 + u64::from(n))));
    fake.held.borrow_mut().extend(places);
    fake
}

/// The owner of Midgard, who runs the host.
pub fn person() -> AppState {
    let mut s = managed_state(COMMUNITY);
    s.account.username = "ada".into();
    s.account.user_id = Some(s.communities[0].owner);
    s.diagnostics.instance_name = Some("dilla.example".into());
    s.reports.host_admin = true;
    s
}

pub struct Page<'a> {
    pub host: Entity<UserSettingsHost>,
    pub cx: &'a mut VisualTestContext,
    pub desk: Rc<Fake>,
}

/// The Reports page over `desk`, 1440 wide.
pub fn page(cx: &mut TestAppContext, desk: Fake) -> Page<'_> {
    page_of(cx, desk, person())
}

pub fn page_of(cx: &mut TestAppContext, desk: Fake, state: AppState) -> Page<'_> {
    let desk = Rc::new(desk);
    host_reports::set_test_desk(Some(desk.clone()));
    dilla_desktop::format::pin_locale("en-GB");
    cx.update(dilla_desktop::install);
    cx.update(|cx| cx.set_reduce_motion(true));
    let ctx = SlotCx {
        state: Arc::new(state),
        clock: Clock::Fixed {
            now: NOW,
            utc: true,
        },
        ..SlotCx::default()
    };
    let (host, cx) = cx.add_window_view(|_, cx| {
        let mut h = UserSettingsHost::new(Some(UserSection::Appearance), None, ctx, cx);
        h.set_opened_over(Some(COMMUNITY));
        h
    });
    let mut page = Page { host, cx, desk };
    page.resize(1440.0, 900.0);
    page.host
        .update(page.cx, |h, cx| h.request(Dest::Section(REPORTS), cx));
    page.settle();
    page
}

impl Page<'_> {
    pub fn resize(&mut self, w: f32, h: f32) {
        self.cx
            .simulate_resize(gpui::size(gpui::px(w), gpui::px(h)));
        self.settle();
    }

    /// Draws until nothing is left to do.
    pub fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.cx.run_until_parked();
    }

    pub fn state(&mut self, change: impl FnOnce(&mut AppState)) {
        let mut state = person();
        change(&mut state);
        self.host
            .update(self.cx, |h, cx| h.set_state(Arc::new(state), cx));
        self.settle();
    }

    pub fn says(&mut self, text: &str) -> bool {
        says(&tree_now(self.cx), text)
    }

    pub fn has(&mut self, role: &str, name: &str) -> bool {
        tree_now(self.cx).find(role, name).is_some()
    }

    pub fn click(&mut self, role: &str, name: &str) {
        click_node(self.cx, role, name);
        self.settle();
    }

    pub fn press(&mut self, key: &'static str) {
        self.cx.simulate_keystrokes(key);
        self.cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse(key).expect("a key"),
        });
        self.settle();
    }

    /// The role and the name of what has the focus.
    pub fn focused(&mut self) -> (String, String) {
        let tree = tree_now(self.cx);
        tree.focused().map_or_else(Default::default, |n| {
            (n.role.clone(), n.name().unwrap_or_default().to_owned())
        })
    }

    /// The accessible names of the rows.
    pub fn rows(&mut self) -> Vec<String> {
        tree_now(self.cx)
            .nodes
            .iter()
            .filter(|n| n.role == "ListBoxOption")
            .filter_map(|n| n.name().map(str::to_owned))
            .collect()
    }

    /// Who filed the reports of the rows.
    pub fn who(&mut self) -> Vec<String> {
        let first = |r: String| r.split(',').next().unwrap_or_default().to_owned();
        self.rows().into_iter().map(first).collect()
    }

    pub fn announced(&mut self) -> Option<String> {
        self.cx.update(|window, cx| {
            dilla_desktop_ui::a11y::last_announcement(window, cx).map(|s| s.to_string())
        })
    }

    /// Whether a screen reader reads `text` out as it comes.
    pub fn reads_out(&mut self, text: &str) -> bool {
        tree_now(self.cx);
        self.cx.update(|window, _| {
            let tree = window.a11y_tree_update().expect("accessibility is on");
            let mut nodes = tree.nodes.iter();
            nodes.any(|(_, n)| n.label() == Some(text) && n.live().is_some())
        })
    }

    /// Opens the report that `who` filed, by a click on its row.
    pub fn open(&mut self, who: &str) {
        let row = self
            .rows()
            .into_iter()
            .find(|r| r.starts_with(who))
            .unwrap_or_else(|| panic!("a report by {who}"));
        self.click("ListBoxOption", &row);
    }

    /// What this device knows of report `n`'s message from now on, once the page has looked again.
    pub fn now_held(&mut self, n: u8, held: Held) {
        self.desk.held.borrow_mut().insert(id(n), held);
        self.wait_for_a_look();
    }

    /// The page looks by itself while it does not know, and else when something changed on this device.
    pub fn wait_for_a_look(&mut self) {
        self.wait(4);
    }

    pub fn wait(&mut self, secs: u64) {
        self.cx
            .executor()
            .advance_clock(std::time::Duration::from_secs(secs));
        self.settle();
    }

    /// What the settings ask before the page is left with something unsaved.
    pub fn asks_first(&mut self) -> bool {
        self.has("AlertDialog", "Discard unsaved changes?")
            || self.has("Dialog", "Discard unsaved changes?")
    }

    /// The connection was lost and is back.
    pub fn reconnect(&mut self, readies: u64) {
        self.state(|s| s.connection.readies = readies);
    }

    pub fn answer_next(&mut self, page: Listing) {
        self.desk.pages.borrow_mut().push_back(page);
    }
}

pub fn with_page(page: Listing) -> Fake {
    let fake = Fake::default();
    fake.pages.borrow_mut().push_back(page);
    fake
}
