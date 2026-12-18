//! Who the server settings' own sections send to: the client's [`ServerAdmin`], or, in a test window (feature
//! `test-hooks`), a [`TestAdmin`] that records each call and answers at once. A section asks [`Admin`] instead of the
//! client, so a test sees exactly what the section would send. Nothing here logs.

use std::rc::Rc;

use dilla_client::features::server_admin::{AdminError, Reply, ServerAdmin};
use dilla_client::state::server_admin::InviteId;
use dilla_client::state::{CommunityId, UserId};
use std::future::Future;
use std::pin::Pin;

/// What a section asked of the server admin client (feature `test-hooks`: what [`TestAdmin`] records).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdminCall {
    /// Overview: the server's new name.
    Rename(String),
    /// Overview: the inactive timeout, in seconds (the AFK field).
    SetAfk(u64),
    Leave,
    DeleteServer,
    Transfer(UserId),
    RevokeInvite(InviteId),
}

/// Tests (feature `test-hooks`): the client stands in here. Every call is recorded and answers `Ok`, or a refusal while
/// `fail` is set.
#[cfg(feature = "test-hooks")]
#[derive(Default)]
pub struct TestAdmin {
    pub calls: std::cell::RefCell<Vec<AdminCall>>,
    pub fail: std::cell::Cell<bool>,
}

/// An answer on its way.
pub type Answer<T> = Pin<Box<dyn Future<Output = Result<T, AdminError>>>>;

/// The one the sections send to.
#[derive(Clone)]
pub enum Admin {
    Client(ServerAdmin),
    #[cfg(feature = "test-hooks")]
    Test(Rc<TestAdmin>),
}

impl Admin {
    pub fn of(client: Option<&Rc<dilla_client::Client>>) -> Option<Self> {
        client.map(|c| Self::Client(c.server_admin()))
    }

    fn send<T: 'static>(
        &self,
        call: AdminCall,
        dialog: bool,
        ok: impl FnOnce() -> T,
        real: impl FnOnce(&ServerAdmin) -> Reply<T>,
    ) -> Answer<T> {
        match self {
            Self::Client(admin) => {
                drop((call, ok));
                // A confirm dialog's action (leave, delete, hand over, revoke) runs under `dilla_client::waited`, which is meant
                // for a confirm dialog's request; an immediate control's (rename, AFK) does not.
                let reply = if dialog {
                    dilla_client::waited(|| real(admin))
                } else {
                    real(admin)
                };
                Box::pin(reply.wait())
            }
            #[cfg(feature = "test-hooks")]
            Self::Test(test) => {
                test.calls.borrow_mut().push(call);
                let answer = if test.fail.get() {
                    Err(AdminError {
                        status: 0,
                        code: "E_NETWORK".to_owned(),
                    })
                } else {
                    Ok(ok())
                };
                Box::pin(async move { answer })
            }
        }
    }

    pub fn rename(&self, community: CommunityId, name: &str) -> Answer<()> {
        self.send(
            AdminCall::Rename(name.to_owned()),
            false,
            || (),
            |a| a.rename(community, name),
        )
    }

    pub fn set_afk(&self, community: CommunityId, seconds: u64) -> Answer<()> {
        self.send(
            AdminCall::SetAfk(seconds),
            false,
            || (),
            |a| a.set_afk(community, seconds),
        )
    }

    pub fn leave(&self, community: CommunityId) -> Answer<()> {
        self.send(AdminCall::Leave, true, || (), |a| a.leave(community))
    }

    pub fn delete_community(&self, community: CommunityId) -> Answer<()> {
        self.send(
            AdminCall::DeleteServer,
            true,
            || (),
            |a| a.delete_community(community),
        )
    }

    pub fn transfer_ownership(&self, community: CommunityId, to: UserId) -> Answer<()> {
        self.send(
            AdminCall::Transfer(to),
            true,
            || (),
            |a| a.transfer_ownership(community, to),
        )
    }

    pub fn revoke_invite(&self, community: CommunityId, invite: InviteId) -> Answer<()> {
        self.send(
            AdminCall::RevokeInvite(invite),
            true,
            || (),
            |a| a.revoke_invite(community, invite),
        )
    }
}
