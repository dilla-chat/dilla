//! Who the server settings' own sections send to: the client's [`ServerAdmin`], or, in a test window (feature
//! `test-hooks`), a [`TestAdmin`] that records each call and answers at once. A section asks [`Admin`] instead of the
//! client, so a test sees exactly what the section would send. Nothing here logs.

use std::rc::Rc;

use dilla_client::features::channel_access::ChannelDraft;
use dilla_client::features::channel_save::ChannelSaved;
use dilla_client::features::server_admin::{AdminError, Direction, Parent, Reply, ServerAdmin};
use dilla_client::state::roles::RoleId;
use dilla_client::state::server_admin::Access;
use dilla_client::state::server_admin::{GifRating, GifSettings, InviteId, WelcomeSettings};
use dilla_client::state::{ChannelId, CommunityId, UserId};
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
    /// Channels: a move, at once.
    MoveChannel(ChannelId, Direction),
    /// A category's new name.
    UpdateChannel(ChannelId),
    /// The Edit dialog's Save, all of it as one.
    SaveChannel(ChannelId, ChannelDraft),
    /// Edit channel: "Show the changes".
    LoadAccess,
    /// Emoji & GIFs: the read of the GIF settings.
    ReadGifs,
    SetGifKey,
    ClearGifKey,
    SetGifRating(GifRating),
    /// New members: the open's reads, and the draft bar's Save of each part.
    ReadWelcome,
    SaveWelcome(WelcomeSettings),
    ReadJoinRole,
    SetJoinRole(Option<RoleId>),
    /// New members: the Retry of an unanswered Welcome request (its operation: 1 the read, 2 the save).
    RetryWelcome(u64),
}

/// Tests (feature `test-hooks`): the client stands in here. Every call is recorded and answers `Ok`, or a refusal while
/// `fail` is set.
#[cfg(feature = "test-hooks")]
#[derive(Default)]
pub struct TestAdmin {
    pub calls: std::cell::RefCell<Vec<AdminCall>>,
    pub fail: std::cell::Cell<bool>,
    /// The welcome settings the test Bot holds (`None`: never configured).
    pub welcome: std::cell::RefCell<Option<WelcomeSettings>>,
    /// The join role the test Bot holds.
    pub join_role: std::cell::Cell<Option<RoleId>>,
    /// The test Bot leaves the Welcome requests unanswered (each is recorded, and comes back `Uncertain`).
    pub unanswered: std::cell::Cell<bool>,
    /// `Some(n)`: after `n` more calls answer, the next one sent through [`Admin`] is refused, once.
    pub fail_after: std::cell::Cell<Option<usize>>,
    /// What the next Save of a channel did (`None`: all of it).
    pub channel_saved: std::cell::RefCell<Option<ChannelSaved>>,
}

#[cfg(feature = "test-hooks")]
impl TestAdmin {
    /// Whether the call being sent now is refused: always while `fail`, or once when `fail_after` runs out.
    fn refuses(&self) -> bool {
        if self.fail.get() {
            return true;
        }
        match self.fail_after.get() {
            Some(0) => {
                self.fail_after.set(None);
                true
            }
            Some(n) => {
                self.fail_after.set(Some(n - 1));
                false
            }
            None => false,
        }
    }
}

/// An answer on its way.
pub type Answer<T> = Pin<Box<dyn Future<Output = Result<T, AdminError>>>>;

/// The one the sections send to.
#[derive(Clone)]
pub enum Admin {
    /// The client's handle (a cheap `Arc`), never the client itself: a save in flight must not keep the client alive
    /// past sign-out or Forget, which unwrap it.
    Client(ServerAdmin),
    #[cfg(feature = "test-hooks")]
    Test(Rc<TestAdmin>),
}

impl Admin {
    pub fn of(client: Option<&Rc<dilla_client::Client>>) -> Option<Self> {
        client.map(|c| Self::Client(c.server_admin()))
    }

    /// The GIF settings of `community`, into the state.
    pub fn load_gifs(&self, community: CommunityId) -> Answer<GifSettings> {
        self.send(
            AdminCall::ReadGifs,
            false,
            || GifSettings {
                on: false,
                rating: GifRating::ALL[0],
            },
            |a| a.load_gifs(community),
        )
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
                // A confirm dialog's action (leave, delete, hand over, revoke, remove the Giphy key) runs under
                // `dilla_client::waited`, which is meant for a confirm dialog's request; an immediate one does not.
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
                let answer = if test.refuses() {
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

    pub fn move_channel(&self, channel: ChannelId, direction: Direction) -> Answer<()> {
        self.send(
            AdminCall::MoveChannel(channel, direction),
            false,
            || (),
            |a| a.move_channel(channel, direction),
        )
    }

    pub fn update_channel(
        &self,
        channel: ChannelId,
        name: Option<&str>,
        topic: Option<&str>,
        parent: Parent,
        slowmode: Option<u32>,
    ) -> Answer<()> {
        self.send(
            AdminCall::UpdateChannel(channel),
            false,
            || (),
            |a| a.update_channel(channel, name, topic, parent, slowmode),
        )
    }

    pub fn load_access(&self, community: CommunityId) -> Answer<Access> {
        self.send(
            AdminCall::LoadAccess,
            false,
            || Access {
                overwrites_loaded: true,
                ..Access::default()
            },
            |a| a.load_access(community),
        )
    }

    pub fn save_channel(&self, channel: ChannelId, draft: ChannelDraft) -> Answer<ChannelSaved> {
        self.send(
            AdminCall::SaveChannel(channel, draft.clone()),
            false,
            || match self {
                Self::Client(_) => ChannelSaved::default(),
                #[cfg(feature = "test-hooks")]
                Self::Test(test) => test.channel_saved.borrow_mut().take().unwrap_or_default(),
            },
            |a| a.save_channel(channel, draft),
        )
    }

    pub fn set_gif_key(
        &self,
        community: CommunityId,
        key: zeroize::Zeroizing<String>,
    ) -> Answer<()> {
        self.send(
            AdminCall::SetGifKey,
            false,
            || (),
            |a| a.set_gif_key(community, key),
        )
    }

    pub fn clear_gif_key(&self, community: CommunityId) -> Answer<()> {
        self.send(
            AdminCall::ClearGifKey,
            true,
            || (),
            |a| a.clear_gif_key(community),
        )
    }

    pub fn set_gif_rating(&self, community: CommunityId, rating: GifRating) -> Answer<()> {
        self.send(
            AdminCall::SetGifRating(rating),
            false,
            || (),
            |a| a.set_gif_rating(community, rating),
        )
    }
}
