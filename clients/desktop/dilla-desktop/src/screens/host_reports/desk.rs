//! What the Reports page asks for, and of whom: the client, or a test's own desk.

use std::cell::RefCell;
use std::rc::Rc;

use dilla_client::Client;
use dilla_client::features::attachments::{Descriptor, Opened, open_thumbnail};
use dilla_client::features::reports::{Held, ReportPage, ReportStatus, Sought};
use dilla_client::features::server_admin::AdminError;
use dilla_client::state::{ChannelId, ReportId};
use zeroize::Zeroizing;

use crate::screens::messages::report::Answer;

/// The host's queue, and what this device knows of its reports.
pub trait Desk {
    fn list(
        &self,
        asked: usize,
        before: Option<ReportId>,
    ) -> Answer<Result<ReportPage, AdminError>>;
    /// Where the reported messages are on this device, in the same order. `None`: the client stopped.
    fn look_up(&self, sought: Vec<(ReportId, Sought)>) -> Answer<Option<Vec<Held>>>;
    /// Moves a report from `seen`, the status the person decided on, to another.
    fn set_status(
        &self,
        id: ReportId,
        seen: ReportStatus,
        to: ReportStatus,
        note: String,
    ) -> Answer<Result<(), AdminError>>;
    /// The small preview that came inside the report: nothing is fetched for it.
    fn preview(&self, file: &Descriptor) -> Option<Zeroizing<Vec<u8>>>;
    /// Fetches the file from `channel`, or says the code it stopped with.
    fn open(&self, channel: ChannelId, file: &Descriptor) -> Answer<Result<Opened, String>>;
}

struct ClientDesk(Rc<Client>);

impl Desk for ClientDesk {
    fn list(
        &self,
        asked: usize,
        before: Option<ReportId>,
    ) -> Answer<Result<ReportPage, AdminError>> {
        let answer = self.0.reports().list_reports(asked, before);
        Box::pin(answer.wait())
    }

    fn look_up(&self, sought: Vec<(ReportId, Sought)>) -> Answer<Option<Vec<Held>>> {
        let sought = sought.into_iter().map(|(_, s)| s).collect();
        let answer = self.0.reports().look_up(sought);
        Box::pin(async move { answer.wait().await.ok() })
    }

    fn set_status(
        &self,
        id: ReportId,
        seen: ReportStatus,
        to: ReportStatus,
        note: String,
    ) -> Answer<Result<(), AdminError>> {
        let answer = self.0.reports().set_report_status(id, seen, to, &note);
        Box::pin(answer.wait())
    }

    fn preview(&self, file: &Descriptor) -> Option<Zeroizing<Vec<u8>>> {
        open_thumbnail(file).ok()
    }

    fn open(&self, channel: ChannelId, file: &Descriptor) -> Answer<Result<Opened, String>> {
        let answer = self.0.attachments().open_reported(channel, file);
        Box::pin(async move {
            match answer.await {
                Ok(Ok(opened)) => Ok(opened),
                Ok(Err(e)) => Err(e.to_string()),
                Err(_) => Err("E_STOPPED".to_owned()),
            }
        })
    }
}

thread_local! {
    static TEST_DESK: RefCell<Option<Rc<dyn Desk>>> = const { RefCell::new(None) };
}

/// Makes `desk` answer for every host of this thread (tests and fixtures only).
#[doc(hidden)]
pub fn set_test_desk(desk: Option<Rc<dyn Desk>>) {
    TEST_DESK.with(|d| *d.borrow_mut() = desk);
}

/// Who answers for `client`'s host. `None` in a fixture without a desk.
pub(super) fn desk_for(client: Option<&Rc<Client>>) -> Option<Rc<dyn Desk>> {
    TEST_DESK
        .with(|d| d.borrow().clone())
        .or_else(|| client.map(|c| Rc::new(ClientDesk(c.clone())) as Rc<dyn Desk>))
}
