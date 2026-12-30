//! Who the server settings' own sections send to: the client's [`ServerAdmin`], or, in a test window (feature
//! `test-hooks`), a [`TestAdmin`] that records each call and answers at once. A section asks [`Admin`] instead of the
//! client, so a test sees exactly what the section would send. Nothing here logs.

use std::rc::Rc;

use dilla_client::features::bot_admin::BotAdmin;
use dilla_client::features::channel_access::AccessDraft;
use dilla_client::features::server_admin::{AdminError, Direction, Parent, Reply, ServerAdmin};
use dilla_client::state::roles::RoleId;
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
    /// The Edit dialog's Save: the fields (name, topic, category, slow mode).
    UpdateChannel(ChannelId),
    /// The Edit dialog's Save: the history depth for new members.
    SetHistory(ChannelId, i64),
    /// The Edit dialog's Save: the access picker's draft.
    SaveAccess(ChannelId),
    /// The Edit dialog's Save: one entry of Advanced permissions (both masks 0 removes it).
    SetOverwrite {
        channel: ChannelId,
        kind: u8,
        target: [u8; 16],
        allow: u32,
        deny: u32,
    },
    /// The Edit dialog's Save: the Bot channel switch.
    MarkBotChannel(ChannelId, bool),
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
    /// The client's handles (cheap `Arc`s), never the client itself: a save in flight must not keep the client alive
    /// past sign-out or Forget, which unwrap it.
    Client { server: ServerAdmin, bot: BotAdmin },
    #[cfg(feature = "test-hooks")]
    Test(Rc<TestAdmin>),
}

impl Admin {
    pub fn of(client: Option<&Rc<dilla_client::Client>>) -> Option<Self> {
        client.map(|c| Self::Client {
            server: c.server_admin(),
            bot: c.bot_admin(),
        })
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
            Self::Client { server: admin, .. } => {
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

    pub fn set_history_policy(&self, channel: ChannelId, depth: i64) -> Answer<()> {
        self.send(
            AdminCall::SetHistory(channel, depth),
            false,
            || (),
            |a| a.set_history_policy(channel, depth),
        )
    }

    pub fn save_access(&self, channel: ChannelId, draft: AccessDraft) -> Answer<()> {
        self.send(
            AdminCall::SaveAccess(channel),
            false,
            || (),
            |a| a.save_access(channel, draft),
        )
    }

    pub fn set_overwrite(
        &self,
        community: CommunityId,
        channel: ChannelId,
        entry: (u8, [u8; 16]),
        allow: u32,
        deny: u32,
    ) -> Answer<()> {
        let call = AdminCall::SetOverwrite {
            channel,
            kind: entry.0,
            target: entry.1,
            allow,
            deny,
        };
        self.send(
            call,
            false,
            || (),
            |a| a.set_overwrite(community, channel, entry.0, entry.1, allow, deny),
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

    /// The Bot channel mark (the Bot admin's request): `None` once it went through, else the refusal's code.
    pub fn mark_bot_channel(
        &self,
        community: CommunityId,
        channel: ChannelId,
        on: bool,
    ) -> Pin<Box<dyn Future<Output = Option<String>>>> {
        match self {
            Self::Client { bot: admin, .. } => {
                let reply = if on {
                    admin.mark_bot_channel(community, channel)
                } else {
                    admin.unmark_bot_channel(community, channel)
                };
                Box::pin(async move {
                    match reply.await {
                        Ok(Ok(())) => None,
                        Ok(Err(e)) => Some(crate::screens::bot_admin::bot_page::refusal_of(&e).0),
                        Err(_) => Some("E_DROPPED".to_owned()),
                    }
                })
            }
            #[cfg(feature = "test-hooks")]
            Self::Test(test) => {
                test.calls
                    .borrow_mut()
                    .push(AdminCall::MarkBotChannel(channel, on));
                let failed = test.refuses().then(|| "E_NETWORK".to_owned());
                Box::pin(async move { failed })
            }
        }
    }
}
