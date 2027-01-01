//! Area **dms** (Task 13): open or create a DM, the DM list and DM unread.
//!
//! Ports: the DM list and DmPicker in packages/web/src/screens/Shell.tsx, and controller.ts's DM half (`reloadDms`,
//! `loadDms`, `publishDms`, `openDm`, a DM's `openChannel`).
//!
//! The list is `GET /v1/dms`, read on every ready, after an open, and at an interval while online (the engine keeps a
//! Welcome for a group it does not expect without saying so; the web reloads its DMs on that signal, see the task
//! report). A DM is a text channel of no community: its group is opened through the sync engine as a channel's is, its
//! timeline is `AppState::timelines` under its channel id and its badge `AppState::unread` under the same id (the
//! publisher reads both for every kind-0 group, a DM's included).

use std::sync::Arc;

use tokio::sync::{oneshot, watch};

use crate::client::{Client, ClientError, Inner};
use crate::gateway::frames::Value;
use crate::state::dms::{DmSummary, decode_dm_opened, decode_dms};
use crate::state::unread::BadgeState;
use crate::state::{AppState, ChannelId, MessageId, UserId};

use super::trust::{dm_group_state, memory};

/// How many people a group DM holds, its opener included: the server's default `livekit.max_voice_participants`. The
/// client is not told the instance's value, so a stricter instance's refusal shows in the picker.
pub const GROUP_DM_MAX: usize = 25;

/// The dms area's handle for dms: cheap to clone, no I/O on construction.
#[derive(Clone)]
pub struct Dms {
    inner: Arc<Inner>,
    state: watch::Receiver<Arc<AppState>>,
}

impl Client {
    /// The [`Dms`] handle.
    pub fn dms(&self) -> Dms {
        Dms {
            inner: self.inner().clone(),
            state: self.state(),
        }
    }
}

/// controller.ts `KnownDm`: a DM the instance lists, and its text group once known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct KnownDm {
    pub channel: [u8; 16],
    pub kind: u8,
    pub members: Vec<[u8; 16]>,
    pub deleted: Vec<[u8; 16]>,
    pub group: Option<[u8; 16]>,
}

fn net(e: crate::sync::api::ApiError) -> ClientError {
    if e.status == 0 && e.code == "E_NETWORK" {
        ClientError::Network(e.detail)
    } else {
        ClientError::Sync(e.code)
    }
}

fn idem() -> Vec<u8> {
    let mut b = vec![0u8; 16];
    let _ = getrandom::fill(&mut b);
    b
}

/// How often a DM whose text group is unknown is looked up again (`GET /v1/channels/{id}`). It only spares a burst of
/// reloads (a ready, `open_dm`, `open`) the same read: it is shorter than the shortest list poll ([`poll_interval`]), so
/// every poll asks again, as controller.ts `loadDms` does on every load. A DM listed in the moment between its opener's
/// `POST /v1/dms` and their group's registration answers "no group" once; a longer retry left it unjoined that long.
pub(crate) const LOOKUP_RETRY: std::time::Duration = std::time::Duration::from_secs(10);

/// The DM list's poll interval after `step` reads without a ready: 15 s, 30 s, then 120 s. A DM another person opens is
/// read at once on its Welcome (`SyncHooks::unexpected_welcome`, Task 28 item 17); the poll stays as the fallback for a
/// list change no Welcome announces (a DM left or renamed by its other members).
pub(crate) fn poll_interval(step: u32) -> std::time::Duration {
    std::time::Duration::from_secs(match step {
        0 => 15,
        1 => 30,
        _ => 120,
    })
}

/// Whether a DM whose text group is unknown is looked up now: never looked up, or not within [`LOOKUP_RETRY`].
pub(crate) fn should_look_up(last: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    last.is_none_or(|t| now.duration_since(t) >= LOOKUP_RETRY)
}

/// The total unread and mention counts of every DM (the Home tile's badge, `home.tileLabel`).
pub fn home_counts(s: &AppState) -> BadgeState {
    let mut total = BadgeState::default();
    for dm in s.dms.all() {
        if let Some(b) = s.unread.get(&dm.id) {
            total.unread += b.unread;
            total.mentions += b.mentions;
        }
    }
    total
}

/// DmPicker's members (Shell.tsx `pickerMembers`): everyone in the selected server but this account, by name, or every
/// server's members when none is selected.
pub fn picker_members(
    s: &AppState,
    community: Option<crate::state::CommunityId>,
) -> Vec<crate::state::Member> {
    picker_members_in(s, community, &super::collate::locale())
}

/// [`picker_members`] ordered by the names of the locale `tag` (BCP 47), not the process locale.
pub fn picker_members_in(
    s: &AppState,
    community: Option<crate::state::CommunityId>,
    tag: &str,
) -> Vec<crate::state::Member> {
    let own = s.account.user_id;
    let mut out: Vec<crate::state::Member> = Vec::new();
    let lists: Vec<&Vec<crate::state::Member>> = match community {
        Some(c) => s.members.get(&c).into_iter().collect(),
        None => s
            .communities
            .iter()
            .filter_map(|c| s.members.get(&c.id))
            .collect(),
    };
    for list in lists {
        for m in list {
            if Some(m.user_id) != own && m.kind == 0 && !out.iter().any(|o| o.user_id == m.user_id)
            {
                out.push(m.clone());
            }
        }
    }
    // shell-model.ts `dmCandidates`: by shown name (`localeCompare`, base sensitivity, the viewer's locale), then by user id.
    out.sort_by(|a, b| {
        let shown = |m: &crate::state::Member| {
            if m.display.is_empty() {
                m.username.clone()
            } else {
                m.display.clone()
            }
        };
        super::collate::base_in(tag, &shown(a), &shown(b)).then(a.user_id.0.cmp(&b.user_id.0))
    });
    out
}

/// The DmPicker's type-ahead: the index of the first member at or after `from` (wrapping) whose shown name starts with
/// `prefix`, ignoring case.
pub fn type_ahead(names: &[String], prefix: &str, from: usize) -> Option<usize> {
    if prefix.is_empty() || names.is_empty() {
        return None;
    }
    let prefix = prefix.to_lowercase();
    (0..names.len())
        .map(|i| (from + i) % names.len())
        .find(|&i| names[i].to_lowercase().starts_with(&prefix))
}

impl Dms {
    /// Starts the area's watcher (the DM list and the trust slice), once per client. Idempotent.
    pub fn start(&self) {
        super::trust::start(&self.inner, &self.state);
    }

    /// Feature `testing`: whether the area's watcher runs ([`Dms::start`]).
    #[cfg(feature = "testing")]
    pub fn started(&self) -> bool {
        super::trust::started(&self.inner)
    }

    /// The DM view is showing: the list's poll goes back to its shortest interval.
    pub fn viewing(&self) {
        let area = memory(&self.inner);
        if let Ok(mut m) = area.try_lock() {
            m.poll_step = 0;
        }
    }

    /// Reads the DM list again.
    pub fn reload(&self) -> oneshot::Receiver<Result<(), ClientError>> {
        let inner = self.inner.clone();
        self.inner.spawn(async move { reload(&inner).await })
    }

    /// controller.ts `openDm`: the DM with `user` (made if there is none: `POST /v1/dms`), listed before it answers.
    pub fn open_dm(&self, user: UserId) -> oneshot::Receiver<Result<ChannelId, ClientError>> {
        self.open_with(vec![user])
    }

    /// `POST /v1/dms` with several recipients: the group DM of the caller and `users` (made each time; the instance
    /// gives a group DM a fresh id, and its membership is fixed from then on). The picker offers at most
    /// [`GROUP_DM_MAX`] - 1 people; an instance with a lower cap refuses with its own code.
    pub fn open_group_dm(
        &self,
        users: Vec<UserId>,
    ) -> oneshot::Receiver<Result<ChannelId, ClientError>> {
        self.open_with(users)
    }

    fn open_with(&self, users: Vec<UserId>) -> oneshot::Receiver<Result<ChannelId, ClientError>> {
        let inner = self.inner.clone();
        self.inner.spawn(async move {
            let recipients = users
                .iter()
                .map(|u| Value::Bytes(u.0.to_vec()))
                .collect::<Vec<_>>();
            let body = Value::Array(vec![Value::Array(recipients)]).encode();
            let answer = inner
                .socket_requests()
                .request("POST", "/v1/dms".to_owned(), body.into(), Some(idem()))
                .await
                .map_err(net)?;
            if answer.status != 200 && answer.status != 201 {
                return Err(net(crate::sync::api::ApiError::from_body(
                    answer.status,
                    &answer.body,
                )));
            }
            let channel =
                decode_dm_opened(&answer.body).map_err(|e| ClientError::Sync(e.to_string()))?;
            reload(&inner).await?;
            Ok(ChannelId(channel))
        })
    }

    /// Opens the DM's text group (join, or register for the first one in), so its timeline is kept.
    pub fn open(&self, channel: ChannelId) -> oneshot::Receiver<Result<(), ClientError>> {
        let inner = self.inner.clone();
        self.inner
            .spawn(async move { open_group(&inner, channel).await.map(|_| ()) })
    }

    /// Queues `text` in the DM (opening its group first). The DM's timeline shows it pending until the instance stored
    /// it, as a channel's does.
    pub fn send_text(
        &self,
        channel: ChannelId,
        text: String,
    ) -> oneshot::Receiver<Result<MessageId, ClientError>> {
        self.send_text_with_previews(channel, text, Vec::new())
    }

    /// [`Dms::send_text`] with the link previews this device made for the post (wire 10, `features::preview`).
    pub fn send_text_with_previews(
        &self,
        channel: ChannelId,
        text: String,
        previews: Vec<crate::features::preview::LinkPreview>,
    ) -> oneshot::Receiver<Result<MessageId, ClientError>> {
        let inner = self.inner.clone();
        self.inner.spawn_send(async move {
            let g = open_group(&inner, channel).await?;
            let msg = inner.engine().send_text(g, text, previews).await?;
            Ok(MessageId(msg))
        })
    }

    /// Part C wave 4: says this account shares (`on`) or no longer shares the DM's history with people added later,
    /// as exactly one type-8 envelope queued in the DM's group (opening it first). It is never shown in the timeline;
    /// the DM's switch reads the core's opt-ins again as the group changes ([`crate::state::dms::DmState::opt_ins`]).
    /// An "off" also fails this device's queued, unsent history shares of the group, in the same core call, so none
    /// leaves the device after it (a share already in flight cannot be recalled).
    pub fn set_history_opt_in(
        &self,
        channel: ChannelId,
        on: bool,
    ) -> oneshot::Receiver<Result<MessageId, ClientError>> {
        let inner = self.inner.clone();
        self.inner.spawn_send(async move {
            let g = open_group(&inner, channel).await?;
            let request = zeroize::Zeroizing::new(opt_in_request(on));
            let msg = if on {
                inner.engine().send_with_trust_retry(g, request).await?
            } else {
                inner.engine().send_opt_out(g, request).await?
            };
            Ok(MessageId(msg))
        })
    }
}

/// The envelope type of a DM history opt-in (protocol/04 § History envelopes).
pub const HISTORY_OPT_IN: u64 = 8;

/// The send request of a history opt-in: `[8, null, "on"|"off", [], null]` (the core's `send_prepare`).
pub fn opt_in_request(on: bool) -> Vec<u8> {
    Value::Array(vec![
        Value::Uint(HISTORY_OPT_IN),
        Value::Null,
        Value::Text(if on { "on" } else { "off" }.to_owned()),
        Value::Array(Vec::new()),
        Value::Null,
    ])
    .encode()
}

/// The DM's group, opened through the engine (a DM is a channel of no community). A channel that is no DM of this account
/// is [`ClientError::UnknownChannel`].
pub(crate) async fn open_group(
    inner: &Arc<Inner>,
    channel: ChannelId,
) -> Result<[u8; 16], ClientError> {
    let memory = memory(inner);
    let mut known = memory
        .lock()
        .await
        .dms
        .iter()
        .find(|d| d.channel == channel.0)
        .cloned();
    if known.is_none() {
        reload(inner).await?;
        known = memory
            .lock()
            .await
            .dms
            .iter()
            .find(|d| d.channel == channel.0)
            .cloned();
    }
    let known = known.ok_or(ClientError::UnknownChannel)?;
    let g = inner
        .engine()
        .open_channel(None, channel.0, known.group, false)
        .await?;
    {
        let mut m = memory.lock().await;
        if let Some(dm) = m.dms.iter_mut().find(|d| d.channel == channel.0) {
            dm.group = Some(g);
        }
    }
    publish_dms(inner).await;
    // Wire 9: the own picture record goes to the DM when it is owed one (only a DM this account posted in is).
    crate::features::avatars::runtime::dm_opened(inner, g);
    Ok(g)
}

/// Whether `channel` is a DM of this account that the last DM list read names.
pub(crate) async fn is_dm(inner: &Arc<Inner>, channel: [u8; 16]) -> bool {
    memory(inner)
        .lock()
        .await
        .dms
        .iter()
        .any(|d| d.channel == channel)
}

/// A restore's join pass (protocol/06 § Restore, "Joining for waiting entries"): the DM's group is joined when the DM
/// list names one, as [`open_group`] opens it; `None`, with nothing asked, when it names none. It never registers a
/// group.
pub(crate) async fn join_existing(
    inner: &Arc<Inner>,
    channel: [u8; 16],
) -> Result<Option<[u8; 16]>, crate::sync::SyncError> {
    let memory = memory(inner);
    let known = memory
        .lock()
        .await
        .dms
        .iter()
        .find(|d| d.channel == channel)
        .and_then(|d| d.group);
    let Some(group) = known else {
        return Ok(None);
    };
    let g = inner
        .engine()
        .open_channel(None, channel, Some(group), false)
        .await?;
    {
        let mut m = memory.lock().await;
        if let Some(dm) = m.dms.iter_mut().find(|d| d.channel == channel) {
            dm.group = Some(g);
        }
    }
    publish_dms(inner).await;
    Ok(Some(g))
}

/// controller.ts `loadDms`: the instance's DM list, each DM's text group read once it is known, published. Every DM
/// whose group is known is opened in the background, so a DM another person opened is joined (the web's expected set).
pub(crate) async fn reload(inner: &Arc<Inner>) -> Result<(), ClientError> {
    reload_with(inner, true).await
}

/// [`reload`] without opening any DM: the list and each DM's group are read and published, and nothing is joined. A
/// restore's join pass reads the list so (PR #338): every join it causes goes through the pass's spacing and caps, and
/// only for the DMs its archive names.
pub(crate) async fn reload_list(inner: &Arc<Inner>) -> Result<(), ClientError> {
    reload_with(inner, false).await
}

/// [`reload`]'s read; `open`: each DM whose group is known is opened in the background.
async fn reload_with(inner: &Arc<Inner>, open: bool) -> Result<(), ClientError> {
    let answer = inner
        .socket_requests()
        .request("GET", "/v1/dms".to_owned(), Vec::new().into(), None)
        .await
        .map_err(net)?;
    if answer.status != 200 {
        return Err(net(crate::sync::api::ApiError::from_body(
            answer.status,
            &answer.body,
        )));
    }
    let rows = decode_dms(&answer.body).map_err(|e| ClientError::Sync(e.to_string()))?;
    let memory = memory(inner);
    let before = memory.lock().await.dms.clone();
    let mut next = Vec::with_capacity(rows.len());
    for row in rows {
        let mut group = before
            .iter()
            .find(|d| d.channel == row.channel_id)
            .and_then(|d| d.group);
        let now = std::time::Instant::now();
        let last = memory.lock().await.looked_up.get(&row.channel_id).copied();
        if group.is_none() && should_look_up(last, now) {
            memory.lock().await.looked_up.insert(row.channel_id, now);
            // A failed read leaves the group unknown; a later load asks again after LOOKUP_RETRY.
            group = inner
                .api()
                .get_channel_text_group(&row.channel_id)
                .await
                .ok()
                .flatten();
        }
        if group.is_some() {
            memory.lock().await.looked_up.remove(&row.channel_id);
        }
        next.push(KnownDm {
            channel: row.channel_id,
            kind: row.kind,
            members: row.members,
            deleted: row.deleted,
            group,
        });
    }
    // Wire 9 (ruling F5): a group DM that gained a member is sent the own picture record again, for the newcomer.
    for dm in &next {
        let grew = before
            .iter()
            .any(|b| b.channel == dm.channel && dm.members.iter().any(|m| !b.members.contains(m)));
        if grew && let Some(g) = dm.group {
            crate::features::avatars::runtime::dm_members_added(inner, g);
        }
    }
    let to_open: Vec<KnownDm> = {
        let mut m = memory.lock().await;
        m.dms = next.clone();
        next.into_iter()
            .filter(|d| open && d.group.is_some() && m.opening.insert(d.channel))
            .collect()
    };
    for dm in to_open {
        let (inner2, memory) = (inner.clone(), memory.clone());
        inner.spawn(async move {
            let opened = inner2
                .engine()
                .open_channel(None, dm.channel, dm.group, false)
                .await;
            memory.lock().await.opening.remove(&dm.channel);
            opened?;
            publish_dms(&inner2).await;
            Ok(())
        });
    }
    publish_dms(inner).await;
    // Product P1: a DM is a shared group for its members, so the trust slice is read again with it.
    let _ = super::trust::publish_trust(inner).await;
    Ok(())
}

/// controller.ts `publishDms`: the list as the UI shows it.
pub(crate) async fn publish_dms(inner: &Arc<Inner>) {
    let groups = inner.engine().groups().await;
    let dms = memory(inner).lock().await.dms.clone();
    let list: Vec<DmSummary> = dms
        .iter()
        .map(|dm| DmSummary {
            id: ChannelId(dm.channel),
            kind: dm.kind,
            members: dm.members.iter().copied().map(UserId).collect(),
            deleted: dm.deleted.iter().copied().map(UserId).collect(),
            group: dm_group_state(ChannelId(dm.channel), &groups),
        })
        .collect();
    inner.publish(move |state| {
        if state.dms.list.as_ref() != Some(&list) {
            state.dms.list = Some(list);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Part C wave 4: the opt-in is a type 8 naming no message, its body "on" or "off", with no attachments or thread.
    #[test]
    fn an_opt_in_request_is_a_bare_type_eight() {
        let decoded = |on| Value::decode(&opt_in_request(on)).unwrap();
        for (on, body) in [(true, "on"), (false, "off")] {
            assert_eq!(
                decoded(on),
                Value::Array(vec![
                    Value::Uint(8),
                    Value::Null,
                    Value::Text(body.to_owned()),
                    Value::Array(Vec::new()),
                    Value::Null,
                ])
            );
        }
    }

    #[test]
    fn the_pickers_members_are_by_shown_name_in_the_given_locale() {
        use crate::state::{CommunityId, Member, UserId};
        let c = CommunityId([9; 16]);
        let member = |id: u8, username: &str, display: &str| Member {
            user_id: UserId([id; 16]),
            username: username.into(),
            display: display.into(),
            kind: 0,
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        };
        let mut s = AppState::default();
        s.account.user_id = Some(UserId([1; 16]));
        s.members.insert(
            c,
            vec![
                member(1, "ada", "Ada"),
                member(2, "tom", "Tom"),
                member(3, "bjorn", "Björn"),
                member(4, "asa", "Åsa"),
                member(5, "zed", ""),
                member(6, "simon", "Šimon"),
                member(7, "bjorn2", "Bjorn"),
            ],
        );
        let names = |tag: &str| -> Vec<String> {
            picker_members_in(&s, Some(c), tag)
                .iter()
                .map(|m| {
                    if m.display.is_empty() {
                        m.username.clone()
                    } else {
                        m.display.clone()
                    }
                })
                .collect()
        };
        // English folds Å into A, Š into S; Björn and Bjorn are equal at base strength, so the user id (3 before 7) orders them.
        assert_eq!(
            names("en-US"),
            ["Åsa", "Björn", "Bjorn", "Šimon", "Tom", "zed"]
        );
        // Swedish puts Å after Z, and Ö is a letter of its own after it: Bjorn sorts before Björn.
        assert_eq!(
            names("sv-SE"),
            ["Bjorn", "Björn", "Šimon", "Tom", "zed", "Åsa"]
        );
    }

    #[test]
    fn type_ahead_wraps_and_ignores_case() {
        let names: Vec<String> = ["Ada", "bo", "Bea", "Cy"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        assert_eq!(type_ahead(&names, "b", 0), Some(1));
        assert_eq!(type_ahead(&names, "b", 2), Some(2));
        assert_eq!(type_ahead(&names, "B", 3), Some(1));
        assert_eq!(type_ahead(&names, "be", 0), Some(2));
        assert_eq!(type_ahead(&names, "z", 0), None);
        assert_eq!(type_ahead(&names, "", 0), None);
    }

    // Review fix 2: the list poll backs off 15 s, 30 s, then 120 s, and a ready or the DM view resets it.
    #[test]
    fn the_list_poll_backs_off() {
        use std::time::Duration;
        let steps: Vec<Duration> = (0..5).map(poll_interval).collect();
        assert_eq!(
            steps,
            [15, 30, 120, 120, 120].map(Duration::from_secs).to_vec()
        );
    }

    // Review fix 2: a DM whose text group is unknown is looked up at most once per LOOKUP_RETRY.
    #[test]
    fn unknown_groups_are_looked_up_at_most_once_per_retry() {
        let t0 = std::time::Instant::now();
        assert!(should_look_up(None, t0));
        assert!(!should_look_up(Some(t0), t0 + LOOKUP_RETRY / 2));
        assert!(should_look_up(Some(t0), t0 + LOOKUP_RETRY));
    }

    // A DM listed before its opener registered the text group answers "no group" once; the next poll must ask again,
    // or the DM stays unjoined for a whole retry (the flaky `dm_open_list_send_and_unread`). Every poll, even the
    // shortest, therefore comes after the retry ran out.
    #[test]
    fn every_poll_looks_up_an_unknown_group_again() {
        let t0 = std::time::Instant::now();
        for step in 0..5 {
            assert!(
                should_look_up(Some(t0), t0 + poll_interval(step)),
                "poll step {step}"
            );
        }
    }

    #[test]
    fn home_counts_sum_only_dms() {
        let dm = ChannelId([1; 16]);
        let mut s = AppState::default();
        s.dms.list = Some(vec![DmSummary {
            id: dm,
            kind: 3,
            members: vec![],
            deleted: vec![],
            group: crate::state::ChannelGroupState::Active,
        }]);
        s.unread.insert(
            dm,
            BadgeState {
                unread: 3,
                mentions: 1,
            },
        );
        s.unread.insert(
            ChannelId([2; 16]),
            BadgeState {
                unread: 5,
                mentions: 0,
            },
        );
        assert_eq!(
            home_counts(&s),
            BadgeState {
                unread: 3,
                mentions: 1
            }
        );
    }
}
