//! Publishing a panel: the community's Bot posts it, then its mappings are registered.

use std::collections::HashSet;
use std::sync::Arc;

use super::{SEQ_MAX, emoji_ok};
use crate::client::{Client, Inner};
use crate::features::bot_admin::{BotArg, BotRequest, OpError};
use crate::features::roles::{call_once, refusal};
use crate::gateway::frames::Value;
use crate::http::routes as r;
use crate::state::roles::RoleId;
use crate::state::{ChannelId, CommunityId};
use crate::sync::api::ApiError;

/// SelfRolesSection.tsx: a role name is at most 100 bytes, the whole mapping at most 2200.
const NAME_MAX: usize = 100;
const MAPPINGS_MAX: usize = 2200;

/// One role of a panel: the reaction that picks it, the role, and its name as the panel shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelOption {
    pub emoji: String,
    pub role: RoleId,
    pub name: String,
}

/// Why a panel was not published and registered.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PanelError {
    /// No channel, no role, an empty, long, repeated or control-character emoji, or too large a panel
    /// (`admin.bot.rolePanel.invalid`).
    #[error("invalid role panel")]
    Invalid,
    /// No answer in time: the Bot may have posted. Publishing again with the same request id settles it
    /// (`admin.bot.rolePanel.uncertain`, Retry).
    #[error("the role panel's publication is not confirmed")]
    Uncertain { request_id: [u8; 16] },
    /// The Bot answered the publication with a status other than accepted or forbidden (busy, stale, unavailable, …).
    /// Nothing was posted. The web's command handler keeps its attempt (bot-handlers.ts:496), which the Bot would only
    /// answer again; the desktop's command takes it as a refusal with a fresh request instead (Jonas's decision, Task
    /// 29 fix round 2), and the Role panels page shows its code like a refusal.
    #[error("the Bot's answer to the role panel was {0}")]
    Status(String),
    /// Refused, by code (`admin.bot.rolePanel.error`).
    #[error("the role panel was refused ({0})")]
    Refused(String),
}

/// The accepted panel message's seq, or the failure of a receipt that cannot be read once the Bot has posted: the panel
/// exists, so the answer is uncertain and a retry under the same request id finishes without posting again
/// (bot-handlers.ts:500-501, R30).
fn receipt_seq(data: &[u8], channel: ChannelId, request_id: [u8; 16]) -> Result<u64, PanelError> {
    accepted_seq(data, channel).ok_or(PanelError::Uncertain { request_id })
}

/// A failure after the Bot posted the panel (the registration's refusal, a timeout or a lost answer): the panel exists,
/// so it is uncertain whatever the code, and a retry under the same request id registers it without posting a second
/// one (bot-handlers.ts:533-535).
fn after_post(request_id: [u8; 16]) -> PanelError {
    PanelError::Uncertain { request_id }
}

/// The CBOR the Bot posts from: `[[emoji, role, name], …]`.
pub fn mappings(options: &[PanelOption]) -> Vec<u8> {
    Value::Array(
        options
            .iter()
            .map(|o| {
                Value::Array(vec![
                    Value::Text(o.emoji.trim().to_owned()),
                    Value::Bytes(o.role.to_vec()),
                    Value::Text(o.name.clone()),
                ])
            })
            .collect(),
    )
    .encode()
}

/// SelfRolesSection.tsx `publishPanel`'s check.
pub fn panel_valid(options: &[PanelOption]) -> bool {
    let mut seen = HashSet::new();
    !options.is_empty()
        && options.len() <= 100
        && options.iter().all(|o| {
            let e = o.emoji.trim();
            emoji_ok(e) && o.name.len() <= NAME_MAX && seen.insert(e.to_owned())
        })
        && mappings(options).len() <= MAPPINGS_MAX
}

/// The accepted panel message `[channel, seq]`: its seq, when it names `channel`.
pub fn accepted_seq(data: &[u8], channel: ChannelId) -> Option<u64> {
    let v = Value::decode(data).ok()?;
    match v.as_array()? {
        [c, s] if c.as_bytes() == Some(&channel.0[..]) => {
            s.as_uint().filter(|n| (1..=SEQ_MAX).contains(n))
        }
        _ => None,
    }
}

/// The role panels area's handle.
#[derive(Clone)]
pub struct RolePanels {
    inner: Arc<Inner>,
    admin: crate::features::bot_admin::BotAdmin,
}

impl Client {
    /// The [`RolePanels`] handle. Hold one per page: a Retry of an unconfirmed publication resends its request.
    pub fn role_panels(&self) -> RolePanels {
        RolePanels {
            inner: self.inner().clone(),
            admin: self.bot_admin(),
        }
    }
}

impl RolePanels {
    /// [`RolePanels::publish`] on the client's runtime, for a view on another executor.
    pub fn publish_job(
        &self,
        community: CommunityId,
        channel: ChannelId,
        options: Vec<PanelOption>,
        request_id: [u8; 16],
    ) -> impl std::future::Future<Output = Result<(), PanelError>> + use<> {
        let this = self.clone();
        let rx = self
            .inner
            .spawn(async move { Ok(this.publish(community, channel, &options, request_id).await) });
        async move {
            match rx.await {
                Ok(Ok(answer)) => answer,
                // The runtime stopped: the Bot may or may not have posted, and the request id settles it.
                _ => Err(PanelError::Uncertain { request_id }),
            }
        }
    }

    /// SelfRolesSection.tsx `publishPanel`: the Bot posts the panel into `channel` (a Bot channel; sealed operation 31
    /// at revision 0, answered with the accepted message), then the mappings are registered against that message. A
    /// Retry passes the same `request_id`: the Bot answers what it did and never posts a second panel.
    pub async fn publish(
        &self,
        community: CommunityId,
        channel: ChannelId,
        options: &[PanelOption],
        request_id: [u8; 16],
    ) -> Result<(), PanelError> {
        if !panel_valid(options) {
            return Err(PanelError::Invalid);
        }
        let ops = self.admin.operations(community);
        let answer = ops
            .request(BotRequest {
                operation: 31,
                channel: None,
                args: vec![
                    BotArg::Text(channel.hex()),
                    BotArg::Bytes(mappings(options)),
                ],
                revision: Some(0),
                request_id: Some(request_id),
            })
            .await;
        let result = match answer {
            Ok(r) => r,
            Err(OpError::Uncertain { request_id } | OpError::Unreadable { request_id }) => {
                return Err(PanelError::Uncertain { request_id });
            }
            Err(OpError::Refused { code, .. }) => return Err(PanelError::Refused(code)),
            Err(OpError::Invalid) => return Err(PanelError::Invalid),
        };
        if result.status != 0 {
            let code = status_code(result.status).to_owned();
            return Err(if result.status == 2 {
                PanelError::Refused(code)
            } else {
                PanelError::Status(code)
            });
        }
        let seq = receipt_seq(&result.data, channel, request_id)?;
        self.register(community, request_id, channel, seq, options)
            .await
            .map_err(|_| after_post(request_id))
    }

    /// routes.ts `registerRolePanel`: `PUT …/role-panels [request, channel, seq, [[emoji, role], …]]`, acknowledged
    /// with `[request, count]`.
    async fn register(
        &self,
        community: CommunityId,
        request_id: [u8; 16],
        channel: ChannelId,
        seq: u64,
        options: &[PanelOption],
    ) -> Result<(), ApiError> {
        let rows = options
            .iter()
            .map(|o| {
                Value::Array(vec![
                    Value::Text(o.emoji.trim().to_owned()),
                    Value::Bytes(o.role.to_vec()),
                ])
            })
            .collect();
        let body = Value::Array(vec![
            Value::Bytes(request_id.to_vec()),
            Value::Bytes(channel.0.to_vec()),
            Value::Uint(seq),
            Value::Array(rows),
        ])
        .encode();
        let c = community.hex();
        let raw = call_once::<r::RegisterRolePanel>(
            &self.inner,
            &[&c],
            Some(body),
            Some(request_id.to_vec()),
        )
        .await?;
        let ok = Value::decode(&raw).ok().is_some_and(|v| {
            v.as_array().is_some_and(|a| {
                a.len() == 2
                    && a[0].as_bytes() == Some(&request_id[..])
                    && a[1].as_uint() == Some(options.len() as u64)
            })
        });
        if ok {
            Ok(())
        } else {
            Err(refusal(
                "E_CBOR_SHAPE",
                "invalid role panel acknowledgement",
            ))
        }
    }
}

/// SelfRolesSection.tsx `STATUS_CODE`: a sealed answer's v1 status as the code it stands for.
pub fn status_code(status: u8) -> &'static str {
    match status {
        1 => "E_INVALID",
        2 => "E_FORBIDDEN",
        3 => "E_BOT_STALE",
        4 => "E_CONFLICT",
        5 => "E_UNAVAILABLE",
        6 => "E_BUSY",
        7 => "E_NOT_FOUND",
        8 => "E_UPGRADE_REQUIRED",
        9 => "E_INTERNAL",
        _ => "E_UNKNOWN",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GENERAL: ChannelId = ChannelId([0xc3; 16]);

    /// bot-handlers.ts:498-536: once the Bot has posted the panel, a receipt that cannot be read and any failure of the
    /// registration (a refusal, a timeout, a lost answer) are uncertain under the same request id, never a refusal: a
    /// refusal would let the next publish post a second panel.
    #[test]
    fn a_failure_after_the_post_is_uncertain_under_the_same_request() {
        let request = [0x42; 16];
        let ok = Value::Array(vec![Value::Bytes(GENERAL.0.to_vec()), Value::Uint(7)]).encode();
        assert_eq!(receipt_seq(&ok, GENERAL, request), Ok(7));
        let other = Value::Array(vec![Value::Bytes(vec![9; 16]), Value::Uint(7)]).encode();
        for bad in [&b"\xff\x00"[..], &[][..], &other[..]] {
            assert_eq!(
                receipt_seq(bad, GENERAL, request),
                Err(PanelError::Uncertain {
                    request_id: request
                }),
                "an undecodable or mismatched receipt"
            );
        }
        assert_eq!(
            after_post(request),
            PanelError::Uncertain {
                request_id: request
            },
            "the registration failed after the post"
        );
    }

    #[test]
    fn a_panel_needs_unique_short_emojis_and_its_accepted_message_names_its_channel() {
        let o = |emoji: &str, role: u8| PanelOption {
            emoji: emoji.into(),
            role: [role; 16],
            name: "Readers".into(),
        };
        assert!(panel_valid(&[o("👍", 1), o(" 🎉 ", 2)]));
        assert!(!panel_valid(&[]));
        assert!(!panel_valid(&[o("", 1)]));
        assert!(!panel_valid(&[o("👍", 1), o("👍", 2)]), "repeated");
        assert!(!panel_valid(&[o("a\u{7}", 1)]), "control");
        assert!(!panel_valid(&[o(&"x".repeat(33), 1)]));
        let accepted =
            Value::Array(vec![Value::Bytes(GENERAL.0.to_vec()), Value::Uint(12)]).encode();
        assert_eq!(accepted_seq(&accepted, GENERAL), Some(12));
        assert_eq!(accepted_seq(&accepted, ChannelId([1; 16])), None);
        let zero = Value::Array(vec![Value::Bytes(GENERAL.0.to_vec()), Value::Uint(0)]).encode();
        assert_eq!(accepted_seq(&zero, GENERAL), None);
    }
}
