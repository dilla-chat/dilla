//! Voice moderation (batch 4, Task 12): who a moderator muted or deafened in each community, and the moderator's own
//! actions (mute, deafen, move, disconnect).
//!
//! The state is read from `GET /v1/communities/{id}/voice-moderation` when a community loads and on every op 54 nudge,
//! never from op 50's bits (R9). The instance enforces it in the SFU's grant; this client shows it (the member's tile),
//! locks its own microphone and speaker while it applies to this user ([`own_locked`]), and acts through the routes.
//! The instance decides who may act on whom and where; a refusal is the `E_*` code it answered.

use std::collections::BTreeMap;
use std::sync::Arc;

use tokio::sync::oneshot;

use crate::client::{Client, ClientError, Inner};
use crate::gateway::frames::Value;
use crate::http::routes::{
    DisconnectVoiceMember, GetVoiceModeration, MoveVoiceMember, NoBody, PutVoiceModeration, Raw,
};
use crate::seams::{Http, HttpError};
use crate::state::voice::moderation;
use crate::state::{AppState, ChannelId, CommunityId, UserId};
use crate::sync::requests::SocketHttp;
use crate::sync::value::{DecodeError, Rows, at_least, bin16, u53};

type Done<T> = oneshot::Receiver<Result<T, ClientError>>;

/// The error code the own microphone's toggle answers while a moderator muted this user.
pub const E_MODERATOR_MUTED: &str = "E_MODERATOR_MUTED";

/// One read at a time, so an older list never replaces a newer one (the reads publish under it).
static ORDER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The [`moderation`] bits of `user` in `community` (0: none).
pub fn moderated(state: &AppState, community: CommunityId, user: UserId) -> u8 {
    state
        .voice
        .moderation
        .get(&community)
        .and_then(|m| m.get(&user))
        .copied()
        .unwrap_or(0)
}

/// Whether the own user is muted, and whether deafened, by a moderator in the community the call is in: `(muted,
/// deafened)`. A deafened member is muted as well. `(false, false)` outside a community call.
pub fn own_locked(state: &AppState) -> (bool, bool) {
    let (Some(community), Some(own)) = (state.voice.call.community, state.account.user_id) else {
        return (false, false);
    };
    let bits = moderated(state, community, own);
    let deaf = bits & moderation::DEAFENED != 0;
    (deaf || bits & moderation::MUTED != 0, deaf)
}

/// The route's `[[user_id, flags]…]`: flags 1 muted, 2 deafened; a row with neither is skipped, a repeated user keeps its
/// first row, bits this client does not know are masked off.
pub fn decode_list(raw: &[u8]) -> Result<BTreeMap<UserId, u8>, DecodeError> {
    let rows = Rows::of(raw)?;
    let mut out = BTreeMap::new();
    for row in rows.iter() {
        let r = at_least(row, 2)?;
        let user = UserId(bin16(&r[0])?);
        let flags = (u53(&r[1])? & u64::from(moderation::MUTED | moderation::DEAFENED)) as u8;
        if flags != 0 {
            out.entry(user).or_insert(flags);
        }
    }
    Ok(out)
}

fn refused(e: HttpError) -> ClientError {
    match e {
        HttpError::Status { code: Some(c), .. } => ClientError::Sync(c),
        HttpError::Unanswered { code, .. } => ClientError::Sync(code),
        other => ClientError::Network(other.to_string()),
    }
}

/// The voice moderation handle: cheap to clone, no I/O on construction.
#[derive(Clone)]
pub struct VoiceModeration {
    inner: Arc<Inner>,
}

impl Client {
    /// The [`VoiceModeration`] handle.
    pub fn voice_moderation(&self) -> VoiceModeration {
        VoiceModeration {
            inner: self.inner().clone(),
        }
    }
}

impl VoiceModeration {
    pub(crate) fn new(inner: Arc<Inner>) -> Self {
        Self { inner }
    }

    fn socket(&self) -> SocketHttp<crate::calls::NoHttp> {
        SocketHttp::new(self.inner.socket_requests(), crate::calls::NoHttp)
    }

    /// Reads `community`'s moderation list and places it. A failed read keeps the list held.
    pub fn load(&self, community: CommunityId) -> Done<()> {
        let this = self.clone();
        self.inner.spawn(async move {
            let _one = ORDER.lock().await;
            let Raw(raw) = this
                .socket()
                .call::<GetVoiceModeration>(&[&community.hex()], NoBody)
                .await
                .map_err(refused)?;
            let list = decode_list(&raw).map_err(|e| ClientError::Sync(e.to_string()))?;
            // The soundboard: a user this list newly mutes or deafens stops playing at once.
            let old = this
                .inner
                .snapshot()
                .voice
                .moderation
                .get(&community)
                .cloned();
            crate::features::soundboard::on_moderation(&this.inner, community, old.as_ref(), &list);
            this.inner.publish(move |s| {
                if list.is_empty() {
                    s.voice.moderation.remove(&community);
                } else {
                    s.voice.moderation.insert(community, list);
                }
            });
            Ok(())
        })
    }

    /// Sets `user`'s server mute and deafen in `community` (`PUT …/voice-moderation/{user_id}`, `[muted, deafened]`).
    /// The instance nudges the community (op 54), and the list is read again then; it is read here too, so the caller's
    /// own view is current when this answers.
    pub fn set(
        &self,
        community: CommunityId,
        user: UserId,
        muted: bool,
        deafened: bool,
    ) -> Done<()> {
        let this = self.clone();
        self.inner.spawn(async move {
            let body = Value::Array(vec![
                Value::Uint(u64::from(muted)),
                Value::Uint(u64::from(deafened)),
            ])
            .encode();
            this.socket()
                .call::<PutVoiceModeration>(&[&community.hex(), &user.hex()], Raw(body))
                .await
                .map_err(refused)?;
            let _ = this.load(community).await;
            Ok(())
        })
    }

    /// Moves `user` from the voice channel `from` to `to` (`POST …/voice/{user_id}/move`, `[to]`): the instance cuts the
    /// member from `from`'s call and the member's device joins `to` (an AFK read with reason 4 says where). Never a
    /// managed Bot: the instance refuses it (R21), and no caller offers it.
    pub fn move_member(&self, from: ChannelId, user: UserId, to: ChannelId) -> Done<()> {
        let this = self.clone();
        self.inner.spawn(async move {
            let body = Value::Array(vec![Value::Bytes(to.0.to_vec())]).encode();
            this.socket()
                .call::<MoveVoiceMember>(&[&from.hex(), &user.hex()], Raw(body))
                .await
                .map_err(refused)
        })
    }

    /// Cuts `user` from `channel`'s call (`POST …/voice/{user_id}/disconnect`, `[]`).
    pub fn disconnect(&self, channel: ChannelId, user: UserId) -> Done<()> {
        let this = self.clone();
        self.inner.spawn(async move {
            this.socket()
                .call::<DisconnectVoiceMember>(&[&channel.hex(), &user.hex()], Raw(vec![0x80]))
                .await
                .map_err(refused)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::frames::Value;

    fn row(user: u8, flags: u64) -> Value {
        Value::Array(vec![Value::Bytes(vec![user; 16]), Value::Uint(flags)])
    }

    #[test]
    fn the_list_keeps_flagged_members_and_masks_unknown_bits() {
        let raw = Value::Array(vec![
            row(1, 1),
            row(2, 3),
            row(3, 0),
            row(1, 2),
            row(4, 0x0c | 2),
        ])
        .encode();
        let list = decode_list(&raw).unwrap();
        assert_eq!(
            list.into_iter().collect::<Vec<_>>(),
            vec![
                (UserId([1; 16]), 1),
                (UserId([2; 16]), 3),
                (UserId([4; 16]), 2)
            ]
        );
    }

    #[test]
    fn own_locked_follows_the_calls_community() {
        let mut s = AppState::default();
        let (c, me) = (CommunityId([9; 16]), UserId([5; 16]));
        s.account.user_id = Some(me);
        assert_eq!(own_locked(&s), (false, false));
        s.voice.call.community = Some(c);
        s.voice.moderation.insert(c, BTreeMap::from([(me, 1)]));
        assert_eq!(own_locked(&s), (true, false));
        s.voice.moderation.insert(c, BTreeMap::from([(me, 2)]));
        assert_eq!(own_locked(&s), (true, true));
        s.voice.call.community = Some(CommunityId([8; 16]));
        assert_eq!(own_locked(&s), (false, false));
    }
}
