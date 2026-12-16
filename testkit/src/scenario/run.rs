//! Executes a parsed scenario against a delivery service and N `TestClient`s.
//!
//! The delivery service is `DsStub` unless the scenario says `ds <url>` or the runner was built
//! with `with_ds` (the CLI's `--ds`, which wins over the directive, NV-B2). Against the stub every
//! client shares the one in-memory instance and the runner names the acting device before each
//! call; against a real instance every client holds its own `HttpDs` — its own session and its
//! own gateway connection.

use super::{DeviceListMode, Scenario, Stmt};
use crate::ds::remote::{control_get, control_post, instance_document as remote_instance_document};
use crate::{DeliveryService, DsError, DsStub, HttpDs, InstanceConfig, TestClient, TestkitError};
use dilla_core::assets::{
    AAD_ASSET_MLS, AAD_PLAY_MLS, ASSET_KIND_SOUND, AssetMeta, AssetOp, AssetRecord,
    FORMAT_WAV_PCM16_MONO_48K, PlayOp, PlayPayload, SoundMeta, check_asset_id, decode_op,
    decode_play, derive_asset_id, encode_op, encode_play, record_verifies, seal_sound,
    signing_bytes,
};
use dilla_core::identity::{Kind, Tier};
use dilla_core::ids::{CommunityId, InstanceId, UserId};
use dilla_core::mls::{DillaBinding, GroupKind, MAX_ADDS_PER_COMMIT, external_senders};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct StepResult {
    pub line: usize,
    pub stmt: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RunReport {
    pub steps: Vec<StepResult>,
}

impl RunReport {
    pub fn is_ok(&self) -> bool {
        self.steps.iter().all(|s| s.ok)
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for step in &self.steps {
            out.push_str(&format!(
                "{} line {}: {} {}\n",
                if step.ok { "ok  " } else { "FAIL" },
                step.line,
                step.stmt,
                step.detail
            ));
        }
        out
    }
}

struct GroupRef {
    id: Vec<u8>,
    binding: DillaBinding,
    creator: String,
}

/// The delivery service a scenario runs against.
enum Backend {
    Stub(Box<DsStub>),
    /// A running instance at `base`. Each client's own session and gateway connection.
    Remote {
        base: String,
        clients: BTreeMap<String, HttpDs>,
    },
}

/// Where a remote scenario's clients get their accounts: the invite code `dillad init` minted
/// (the harness mints it with `max_uses` at least the number of clients). There is no other way
/// in — the instance is invite-only and the harness has no back door.
const INVITE_ENV: &str = "DILLA_TESTKIT_INVITE";

pub struct Runner {
    seed: u64,
    clients: BTreeMap<String, TestClient>,
    groups: BTreeMap<String, GroupRef>,
    backend: Option<Backend>,
    instance_id: InstanceId,
    /// `--ds`: wins over any `ds` directive.
    ds_override: Option<String>,
    /// The `ds` directive, when there is no override.
    ds_directive: Option<String>,
    /// The client the last client-scoped statement acted as: whose frames `expect_frame` reads.
    last_actor: Option<String>,
    /// Per client, how much of its inbox `expect_decrypts_all` has already vouched for.
    vouched: BTreeMap<String, usize>,
    /// Which of the comma-separated codes in `DILLA_TESTKIT_INVITE` enrols the next client.
    invite_index: usize,
    /// The instance's external-sender public key, which every `text` and `call` group a remote
    /// scenario creates carries (protocol/01 § External senders). The test host reports it.
    external_sender: Option<Vec<u8>>,
    /// Wire 8: the communities `community` statements made, by name.
    communities: BTreeMap<String, CommunityRef>,
    /// Wire 8: every sound an `asset_add` made, by name, with its signed record.
    sounds: BTreeMap<String, SoundRef>,
    /// Wire 8: each client's catalog of each assets group it is in, by `(client, group id)`: the records it accepted.
    catalogs: BTreeMap<(String, Vec<u8>), BTreeMap<[u8; 16], AssetRecord>>,
    /// Wire 8: the plays each client accepted, by play id.
    heard: BTreeMap<String, BTreeSet<[u8; 16]>>,
    /// Wire 8: the plays each client received and decoded, accepted or dropped, by play id.
    received: BTreeMap<String, BTreeSet<[u8; 16]>>,
    /// Wire 8: the play id of the last `play` of each sound.
    last_play: BTreeMap<String, [u8; 16]>,
    /// Wire 8: how many plays the scenario has sent, for their ids.
    plays_sent: u64,
}

/// A community a `community` statement made: its id and its voice channel's.
struct CommunityRef {
    id: [u8; 16],
    voice: [u8; 16],
    owner: String,
}

/// A sound an `asset_add` made.
struct SoundRef {
    community: [u8; 16],
    record: AssetRecord,
}

impl Runner {
    pub fn new(seed: u64) -> Self {
        Self {
            seed,
            clients: BTreeMap::new(),
            groups: BTreeMap::new(),
            backend: None,
            instance_id: InstanceId::from_bytes([0x11; 16]),
            ds_override: None,
            ds_directive: None,
            last_actor: None,
            vouched: BTreeMap::new(),
            invite_index: 0,
            external_sender: None,
            communities: BTreeMap::new(),
            sounds: BTreeMap::new(),
            catalogs: BTreeMap::new(),
            heard: BTreeMap::new(),
            received: BTreeMap::new(),
            last_play: BTreeMap::new(),
            plays_sent: 0,
        }
    }

    /// Runs every scenario against the instance at `url` (the CLI's `--ds`), whatever `ds`
    /// directive the scenario carries. `None` leaves the choice to the scenario.
    pub fn with_ds(mut self, url: Option<String>) -> Self {
        self.ds_override = url;
        self
    }

    fn ds_url(&self) -> Option<&str> {
        self.ds_override.as_deref().or(self.ds_directive.as_deref())
    }

    fn stub(&mut self) -> Result<&mut DsStub, TestkitError> {
        match self.backend.as_mut() {
            Some(Backend::Stub(stub)) => Ok(stub),
            Some(Backend::Remote { .. }) => Err(TestkitError::Scenario(
                "this statement is the in-memory stub's; the scenario runs against `ds <url>`"
                    .into(),
            )),
            None => Err(no_instance()),
        }
    }

    fn is_remote(&self) -> bool {
        matches!(self.backend, Some(Backend::Remote { .. }))
    }

    /// The delivery service as `client` sees it. The stub is told which device is acting; a
    /// remote client has its own.
    fn ds_for(&mut self, client: &TestClient) -> Result<&mut dyn DeliveryService, TestkitError> {
        match self.backend.as_mut() {
            None => Err(no_instance()),
            Some(Backend::Stub(stub)) => {
                stub.act_as(client.device_id());
                Ok(stub.as_mut())
            }
            Some(Backend::Remote { clients, .. }) => clients
                .get_mut(client.name())
                .map(|ds| ds as &mut dyn DeliveryService)
                .ok_or_else(|| {
                    TestkitError::Scenario(format!("{} holds no session", client.name()))
                }),
        }
    }

    pub fn run(&mut self, scenario: &Scenario) -> Result<RunReport, TestkitError> {
        let mut steps = Vec::new();
        for (index, stmt) in scenario.stmts.iter().enumerate() {
            // The source line, not the statement's position: the parser drops comments and blank
            // lines, and every committed scenario opens with a comment.
            let line = scenario.lines.get(index).copied().unwrap_or(index + 1);
            let label = format!("{stmt:?}");
            let outcome = self.exec(stmt);
            let (ok, detail) = match (stmt, outcome) {
                (Stmt::ExpectReject { code, .. }, Ok(())) => (
                    false,
                    format!("expected rejection {code}, but it succeeded"),
                ),
                (
                    Stmt::ExpectReject {
                        code, status, rule, ..
                    },
                    Err(e),
                ) => {
                    let text = e.to_string();
                    // A rule, when named, must be the one the instance's E_COMMIT_INVALID names:
                    // invariant 4 has a dozen reasons to refuse a commit, and a scenario about one
                    // of them must not pass on another.
                    let rule_ok = match (rule, &e) {
                        (None, _) => true,
                        (Some(want), TestkitError::Ds(DsError::CommitInvalid { reason })) => {
                            reason == want
                        }
                        (Some(_), _) => false,
                    };
                    // The status is checked only when the statement names one (`expect_425`):
                    // it comes from the refusal itself, so a matching code at the wrong status
                    // is a different refusal.
                    let status_ok = match (status, &e) {
                        (None, _) => true,
                        (Some(want), TestkitError::Ds(ds)) => ds.http_status() == *want,
                        (Some(_), _) => false,
                    };
                    let mut wanted = match status {
                        Some(s) => format!("{s} {code}"),
                        None => code.clone(),
                    };
                    if let Some(rule) = rule {
                        wanted.push_str(&format!(" rule={rule}"));
                    }
                    (
                        text.contains(code.as_str()) && status_ok && rule_ok,
                        format!("got {text}, wanted {wanted}"),
                    )
                }
                (_, Ok(())) => (true, String::new()),
                (_, Err(e)) => (false, e.to_string()),
            };
            steps.push(StepResult {
                line,
                stmt: label,
                ok,
                detail,
            });
            if !ok {
                break;
            }
        }
        Ok(RunReport { steps })
    }

    /// How long an `expect_decrypts` / `expect_decrypts_all` keeps syncing before it fails. Against
    /// the instance a `sync` is one 50 ms pump of the WebSocket, and the fan-out of one message to a
    /// thousand connections on a loaded runner (CI, race detector) takes longer than that: the
    /// assertion is "eventually decrypts", so it polls, and the happy path pays nothing extra.
    const EXPECT_WAIT: Duration = Duration::from_secs(60);

    fn exec(&mut self, stmt: &Stmt) -> Result<(), TestkitError> {
        if let Some(actor) = actor_of(stmt) {
            self.last_actor = Some(actor.to_owned());
        }
        match stmt {
            Stmt::ExpectReject { inner, .. } => self.exec(inner),
            Stmt::Ds { url } => {
                if self.ds_override.is_none() {
                    self.ds_directive = Some(url.clone());
                    // `instance` may already have chosen the stub; no client exists yet (the
                    // parser refuses `ds` after one), so the choice is still free.
                    if matches!(self.backend, Some(Backend::Stub(_))) {
                        self.select_backend()?;
                    }
                }
                Ok(())
            }
            Stmt::Instance { .. } => self.select_backend(),
            Stmt::Client {
                name,
                tier,
                kind,
                device_list,
                key_packages,
            } => {
                let count = if *key_packages { Some(4) } else { None };
                self.new_client(name, *tier, *kind, count, *device_list)
            }
            Stmt::PublishKeyPackages { client, count } => {
                self.with_client(client, |c, ds| c.publish_key_packages(ds, *count))
            }
            Stmt::Group {
                name,
                kind,
                target,
                community,
                creator,
                forged_sender,
            } => {
                let binding = DillaBinding {
                    v: 1,
                    instance_id: self.instance_id,
                    community_id: *community,
                    target_id: *target,
                    kind: *kind,
                    policy_version: 1,
                    e2ee_version: 1,
                    media_version: kind.media_version(),
                };
                let mut client = self.take(creator)?;
                let senders = match (&self.external_sender, kind) {
                    // A patched client's group (DS-MEMBERSHIP-01): the instance's credential over
                    // the creator's own key, so no instance proposal could ever verify in it.
                    _ if *forged_sender => Some(external_senders(
                        client.signer().public().to_vec().into(),
                        &self.instance_id,
                    )),
                    (Some(key), GroupKind::Text | GroupKind::Call | GroupKind::Assets) => {
                        Some(external_senders(key.clone().into(), &self.instance_id))
                    }
                    _ => None,
                };
                let result = self
                    .ds_for(&client)
                    .and_then(|ds| client.create_group_with(ds, binding.clone(), senders));
                self.clients.insert(creator.clone(), client);
                self.groups.insert(
                    name.clone(),
                    GroupRef {
                        id: result?,
                        binding,
                        creator: creator.clone(),
                    },
                );
                Ok(())
            }
            Stmt::Join {
                client,
                group,
                external,
                uploader,
                fresh_leaf_key,
            } => {
                let target = self.group(group)?;
                let (id, binding) = (target.id.clone(), target.binding.clone());
                // `invite` takes the joiner out of the map itself (to read its device id), so it
                // must run **before** the joiner is taken here: taking twice returns
                // `unknown client <joiner>` and every `join … via=welcome` fails.
                if !*external {
                    self.invite(client, group)?;
                    self.with_client(client, |actor, ds| actor.join_welcome(ds, &id, &binding))?;
                } else {
                    let uploader = uploader.as_deref().unwrap_or(client);
                    self.with_client_via(client, uploader, |actor, ds| {
                        actor.join_external_with(ds, &id, &binding, *fresh_leaf_key)
                    })?;
                }
                // Wire 8: a device that joins an assets group asks for the catalog (op 3, protocol/04 § Snapshots).
                if binding.kind == GroupKind::Assets {
                    let device = self.device_of(client)?;
                    let request = encode_op(&AssetOp::Request {
                        for_device: *device.as_bytes(),
                    });
                    // A Welcome may be older than the group's epoch (a commit after the one that added the device):
                    // the joiner catches up first.
                    self.with_client(client, |actor, ds| {
                        actor.sync(ds)?;
                        actor
                            .send_raw(ds, &id, &request, AAD_ASSET_MLS, 5)
                            .map(|_| ())
                    })?;
                }
                Ok(())
            }
            Stmt::Send {
                client,
                group,
                body,
            } => {
                let id = self.group(group)?.id.clone();
                self.with_client(client, |actor, ds| actor.send(ds, &id, body).map(|_| ()))
            }
            Stmt::ExpectDecrypts {
                client,
                group,
                body,
            } => {
                let id = self.group(group)?.id.clone();
                let deadline = Instant::now() + Self::EXPECT_WAIT;
                let mut syncs = 0u64;
                loop {
                    let found = self.with_client(client, |actor, ds| {
                        let _ = actor.sync(ds)?;
                        Ok(actor
                            .inbox()
                            .iter()
                            .any(|r| r.group_id == id && r.envelope.body == *body))
                    })?;
                    syncs += 1;
                    if found {
                        break Ok(());
                    }
                    if Instant::now() >= deadline {
                        let state = self.with_client(client, |actor, ds| {
                            Ok(format!(
                                "epoch {:?}, inbox {}, {}",
                                actor.epoch_of(&id),
                                actor.inbox().len(),
                                ds.diagnostics(&id)
                            ))
                        })?;
                        break Err(TestkitError::Assertion(format!(
                            "{client} never decrypted {body:?} after {syncs} syncs in {:?} ({state})",
                            Self::EXPECT_WAIT
                        )));
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
            }
            Stmt::Sync { client } => self.pump(client),
            Stmt::Remove {
                actor,
                group,
                target,
            } => {
                let id = self.group(group)?.id.clone();
                let device = self.device_of(target)?;
                self.with_client(actor, |committer, ds| committer.remove(ds, &id, device))
            }
            Stmt::GoOffline { client } | Stmt::GoOnline { client } => {
                let online = matches!(stmt, Stmt::GoOnline { .. });
                self.with_client(client, |_, ds| ds.set_online(online).map_err(Into::into))
            }
            Stmt::Kick {
                actor,
                target,
                community,
                community_name,
            } => {
                let community = match community_name {
                    Some(name) => Some(self.community(name)?.id),
                    None => *community,
                };
                let (actor, target) = (self.device_of(actor)?, self.device_of(target)?);
                if !self.is_remote() {
                    return Err(DsError::Unsupported(
                        "DsStub does not model instance-originated proposals (invariants 5 and \
                         6); use `ds <url>`"
                            .into(),
                    )
                    .into());
                }
                control_post(
                    "/debug/kick",
                    &format!(
                        "{{\"actor\":\"{}\",\"target\":\"{}\"{}}}",
                        actor.to_hex(),
                        target.to_hex(),
                        community_field(community.as_ref())
                    ),
                )?;
                Ok(())
            }
            Stmt::AdvanceClock { seconds } => {
                if self.is_remote() {
                    // Every online client reads what its socket already holds first: the jump
                    // outlives the heartbeat grace, so the instance's maintenance tick closes the
                    // connections 4009, and a frame left unread in one is gone with it.
                    if let Some(Backend::Remote { clients, .. }) = self.backend.as_mut() {
                        for ds in clients.values_mut() {
                            ds.settle()?;
                        }
                    }
                    control_post("/debug/clock", &format!("{{\"seconds\":{seconds}}}"))?;
                    // A device whose session the jump has outlived signs in again, as a real
                    // client does when its 30-day native session runs out: a scenario that
                    // crosses a retention or inactivity window is otherwise a scenario of 401s.
                    // An offline device refreshes its token and stays offline; a session the
                    // jump did not reach is left alone, connection and all.
                    self.reauthenticate_expired()?;
                } else {
                    DeliveryService::advance_clock(self.stub()?, *seconds)?;
                }
                Ok(())
            }
            Stmt::ExpectFrame { op, fields } => {
                let actor = self.last_actor.clone().ok_or_else(|| {
                    TestkitError::Scenario("expect_frame before any client acted".into())
                })?;
                self.with_client(&actor, |client, ds| {
                    client.sync(ds)?;
                    let matches = |f: &crate::Frame| {
                        f.label() == op
                            && fields
                                .iter()
                                .all(|(k, v)| f.field(k).as_deref() == Some(v.as_str()))
                    };
                    if client.take_frame(matches).is_some() {
                        return Ok(());
                    }
                    let seen: Vec<&str> = client.frames().iter().map(crate::Frame::label).collect();
                    Err(TestkitError::Assertion(format!(
                        "{actor} received no {op} with {fields:?}; unclaimed frames: {seen:?}"
                    )))
                })
            }
            Stmt::Snapshot { name } | Stmt::RestoreSnapshot { name } => {
                if !self.is_remote() {
                    return Err(DsError::Unsupported(
                        "DsStub has no snapshot; use `ds <url>`".into(),
                    )
                    .into());
                }
                let path = if matches!(stmt, Stmt::Snapshot { .. }) {
                    "/debug/snapshot"
                } else {
                    "/debug/restore"
                };
                control_post(path, &format!("{{\"name\":{}}}", json_string(name)))?;
                Ok(())
            }
            Stmt::Commit {
                actor,
                group,
                member_removes_last,
            } => {
                if let Some(group) = group {
                    let id = self.group(group)?.id.clone();
                    let reorder = *member_removes_last;
                    return self.with_client(actor, |committer, ds| {
                        if reorder {
                            committer.commit_member_removes_last(ds, &id)
                        } else {
                            committer.commit(ds, &id)
                        }
                    });
                }
                self.with_client(actor, |committer, ds| {
                    let groups = committer.group_ids();
                    if groups.is_empty() {
                        return Err(TestkitError::Scenario(format!(
                            "{actor} is in no group to commit to"
                        )));
                    }
                    for group_id in groups {
                        committer.commit(ds, &group_id)?;
                    }
                    Ok(())
                })
            }
            Stmt::Leave { client, group } => {
                // The stub issues no instance proposals, so it never holds the instance Remove a
                // leave can race and never answers E_REMOVE_PENDING: a leave scenario against it
                // would pass without ever meeting the refusal it is written for (m7 of the task-9
                // review). It is refused as `kick` is.
                if !self.is_remote() {
                    return Err(DsError::Unsupported(
                        "DsStub does not model instance-originated proposals, so it cannot refuse \
                         a leave with E_REMOVE_PENDING (invariant 6); use `ds <url>`"
                            .into(),
                    )
                    .into());
                }
                let id = self.group(group)?.id.clone();
                self.with_client(client, |leaver, ds| leaver.leave(ds, &id))
            }
            Stmt::JoinMany {
                group,
                count,
                community,
                revoke,
            } => self.join_many(group, *count, community.as_ref(), revoke),
            Stmt::ExpectDecryptsAll { actor } => {
                let vouched = self.vouched.get(actor).copied().unwrap_or(0);
                let deadline = Instant::now() + Self::EXPECT_WAIT;
                let now = loop {
                    let now = self.with_client(actor, |client, ds| {
                        // `sync` applies every drained frame in order and fails on the first one
                        // that does not decrypt, so a clean sync is "all of them decrypted".
                        client.sync(ds)?;
                        Ok(client.inbox().len())
                    })?;
                    if now > vouched {
                        break now;
                    }
                    if Instant::now() >= deadline {
                        return Err(TestkitError::Assertion(format!(
                            "{actor} received no message since its last expect_decrypts_all"
                        )));
                    }
                    std::thread::sleep(Duration::from_millis(25));
                };
                self.vouched.insert(actor.clone(), now);
                Ok(())
            }
            Stmt::ExpectQuarantined { actor } => {
                let device = self.device_of(actor)?.to_hex();
                self.expect_listed("quarantined_devices", &device, actor)
            }
            Stmt::ExpectClosed { group } => {
                let id = hex::encode(&self.group(group)?.id);
                self.expect_listed("closed_groups", &id, group)
            }
            Stmt::Resync {
                client,
                group,
                uploader,
                fresh_leaf_key,
            } => {
                let target = self.group(group)?;
                let (id, binding) = (target.id.clone(), target.binding.clone());
                let uploader = uploader.as_deref().unwrap_or(client);
                self.with_client_via(client, uploader, |actor, ds| {
                    actor.resync_with(ds, &id, &binding, *fresh_leaf_key)
                })
            }
            Stmt::ForkReport { client, group } => {
                let id = self.group(group)?.id.clone();
                self.with_client(client, |actor, ds| actor.fork_report(ds, &id))
            }
            Stmt::Heal { client, group } => {
                let id = self.group(group)?.id.clone();
                self.with_client(client, |actor, ds| actor.heal(ds, &id))
            }
            Stmt::AckCommit { client } => {
                self.with_client(client, |actor, ds| actor.ack_commit(ds))
            }
            Stmt::Admit { group, client } => {
                if !self.is_remote() {
                    return Err(DsError::Unsupported(
                        "DsStub does not model instance-originated proposals (invariant 6); use \
                         `ds <url>`"
                            .into(),
                    )
                    .into());
                }
                let id = hex::encode(&self.group(group)?.id);
                let device = self.device_of(client)?.to_hex();
                control_post(
                    "/debug/admit",
                    &format!("{{\"group\":\"{id}\",\"device\":\"{device}\"}}"),
                )?;
                Ok(())
            }
            Stmt::MarkRevoked { client } => {
                if !self.is_remote() {
                    return Err(DsError::Unsupported(
                        "DsStub keeps no device rows to revoke; use `ds <url>`".into(),
                    )
                    .into());
                }
                let device = self.device_of(client)?.to_hex();
                control_post(
                    "/debug/mark-revoked",
                    &format!("{{\"device\":\"{device}\"}}"),
                )?;
                Ok(())
            }
            Stmt::SendBadCommitment { client, group, len } => {
                let id = self.group(group)?.id.clone();
                self.with_client(client, |actor, ds| actor.send_bad_commitment(ds, &id, *len))
            }
            Stmt::Channel {
                target,
                visibility,
                mode,
                members,
                community,
            } => {
                if !self.is_remote() {
                    return Err(DsError::Unsupported(
                        "DsStub has no channels (invariant 1's mode rule); use `ds <url>`".into(),
                    )
                    .into());
                }
                let users = members
                    .iter()
                    .map(|m| self.user_of(m).map(|u| format!("\"{}\"", u.to_hex())))
                    .collect::<Result<Vec<_>, _>>()?;
                control_post(
                    "/debug/channel",
                    &format!(
                        "{{\"target\":\"{}\",\"visibility\":{},\"mode\":{},\"members\":[{}]{}}}",
                        hex::encode(target),
                        json_string(visibility),
                        json_string(mode),
                        users.join(","),
                        community_field(community.as_ref())
                    ),
                )?;
                Ok(())
            }
            Stmt::Community {
                name,
                owner,
                members,
            } => self.make_community(name, owner, members),
            Stmt::AssetsGroup {
                name,
                community,
                creator,
            } => self.make_assets_group(name, community, creator),
            Stmt::CallStart {
                name,
                community,
                creator,
            } => self.start_community_call(name, community, creator),
            Stmt::AssetAdd {
                client,
                group,
                sound,
            } => self.asset_add(client, group, sound),
            Stmt::AssetRemove {
                client,
                group,
                sound,
            } => self.asset_remove(client, group, sound),
            Stmt::Play {
                client,
                call,
                sound,
            } => self.play(client, call, sound),
            Stmt::ExpectCatalog {
                client,
                group,
                sounds,
            } => self.expect_catalog(client, group, sounds),
            Stmt::ExpectPlayed {
                client,
                call,
                sound,
                from,
            } => self.expect_played(client, call, sound, Some(from)),
            Stmt::ExpectNotPlayed {
                client,
                call,
                sound,
            } => self.expect_played(client, call, sound, None),
        }
    }

    /// Signs every remote client whose session has expired on the instance's clock in again,
    /// with a fresh challenge-response session.
    fn reauthenticate_expired(&mut self) -> Result<(), TestkitError> {
        if !self.is_remote() {
            return Ok(());
        }
        let body = control_get("/debug/state")?;
        let state: serde_json::Value = serde_json::from_slice(&body)
            .map_err(|e| DsError::Protocol(format!("GET /debug/state: {e}")))?;
        let now = state
            .get("now_unix")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| DsError::Protocol("GET /debug/state carries no now_unix".into()))?;
        let Some(Backend::Remote { clients, .. }) = self.backend.as_mut() else {
            return Ok(());
        };
        for (name, ds) in clients.iter_mut() {
            if ds.session_expires() > now {
                continue;
            }
            let client = self
                .clients
                .get(name)
                .ok_or_else(|| TestkitError::Scenario(format!("unknown client {name}")))?;
            ds.reauthenticate(&client.device(), &client.credential_blob())?;
        }
        Ok(())
    }

    /// The stub, or the instance at the `ds` URL. A remote instance's own id replaces the stub's
    /// fixed one, because every group's binding names it (invariant 1).
    fn select_backend(&mut self) -> Result<(), TestkitError> {
        let backend = match self.ds_url() {
            Some(url) => {
                let base = url.trim_end_matches('/').to_owned();
                // protocol/09's discovery document carries the instance id and the current
                // external-sender key, so a remote scenario needs no test host to create groups
                // the instance can propose into.
                let doc = remote_instance_document(&base)?;
                self.instance_id = InstanceId::from_bytes(doc.instance_id);
                self.external_sender = Some(doc.external_sender_pub.to_vec());
                Backend::Remote {
                    base,
                    clients: BTreeMap::new(),
                }
            }
            None => {
                self.instance_id = InstanceId::from_bytes([0x11; 16]);
                Backend::Stub(Box::new(DsStub::new(InstanceConfig {
                    instance_id: self.instance_id,
                    signing_key: [0x77; 32],
                    policy_version: 1,
                    k_frank: [0x09; 32],
                })))
            }
        };
        self.backend = Some(backend);
        Ok(())
    }

    /// Creates a client, enrols it with the delivery service and publishes `key_packages`
    /// KeyPackages plus a last-resort one (none at all when it is `None`). Against an instance it
    /// also publishes the signed device list `device_list` names.
    fn new_client(
        &mut self,
        name: &str,
        tier: Tier,
        kind: Kind,
        key_packages: Option<usize>,
        device_list: DeviceListMode,
    ) -> Result<(), TestkitError> {
        if self.clients.contains_key(name) {
            return Err(TestkitError::Scenario(format!("client {name} exists")));
        }
        let seed = self.seed.wrapping_add(self.clients.len() as u64 + 1);
        let mut user = [0u8; 16];
        user[..8].copy_from_slice(&seed.to_be_bytes());
        // A remote account signup must carry the zero user id; the instance mints the human
        // account id and the client is rebuilt around it after enrollment. The in-memory stub
        // has no signup step, so its deterministic fixture id remains useful there.
        let initial_user = if self.is_remote() {
            UserId::from_bytes([0; 16])
        } else {
            UserId::from_bytes(user)
        };
        let mut client = TestClient::new(name, initial_user, tier, kind, seed)?;
        let remote_base = match self.backend.as_ref() {
            None => return Err(no_instance()),
            Some(Backend::Stub(_)) => None,
            Some(Backend::Remote { base, .. }) => Some(base.clone()),
        };
        let mut packages_published = false;
        if let Some(base) = remote_base {
            let codes = std::env::var(INVITE_ENV).map_err(|_| {
                TestkitError::Scenario(format!(
                    "{INVITE_ENV} is unset: a remote scenario enrols each client through the \
                     instance's bootstrap invite"
                ))
            })?;
            // One code, or several separated by commas: an invite admits at most 1,000 accounts
            // (the schema's `max_uses` ceiling), and the join storm enrols 1,001. A spent invite
            // answers E_INVITE_INVALID, and the next code is tried.
            let codes: Vec<&str> = codes.split(',').filter(|c| !c.is_empty()).collect();
            let enrolled = loop {
                let code = codes.get(self.invite_index).ok_or_else(|| {
                    TestkitError::Scenario(format!("every invite in {INVITE_ENV} is spent"))
                })?;
                match HttpDs::redeem_invite(&base, code, client.new_account(name, name)) {
                    Err(e) if e.code() == "E_INVITE_INVALID" => self.invite_index += 1,
                    other => break other?,
                }
            };
            // The instance mints the user id, and the MLS credential must name it: invariant 4's
            // Add check compares the credential's user with the device's owner. The seed fixes the
            // device and every key, so the client is rebuilt around the minted id unchanged
            // otherwise.
            client = TestClient::new(name, UserId::from_bytes(enrolled.user_id), tier, kind, seed)?;
            if enrolled.device_id != client.device_id() {
                return Err(DsError::Protocol(format!(
                    "registered device {} but the instance answered {}",
                    client.device_id().to_hex(),
                    enrolled.device_id.to_hex()
                ))
                .into());
            }
            // Every account owes a second factor, and an owed session reaches nothing else (not even the
            // gateway): enrol an authenticator app before the first connection.
            let totp = HttpDs::enrol_second_factor(&base, &enrolled.token, false)?;
            let mut ds = HttpDs::with_session(&base, client.device_id(), enrolled.token)?;
            ds.set_totp(totp);
            ds.set_session_expires(enrolled.expires);
            // The user signs its one device into its device list, as a real client does right
            // after registering: invariant 4 refuses any Add whose DSK is in no list the user
            // signed, so a client without one could never be added to anything.
            // `device_list=none`, `device_list=revoked` and `device_list=unlisted` are invariant 4's
            // probes: a user who signed no list, one whose list revokes this device, and a user
            // whose newest list omits this device.
            let added_at = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            match device_list {
                DeviceListMode::Signed => {
                    ds.put_device_list(&enrolled.user_id, &client.signed_device_list(added_at))?;
                }
                DeviceListMode::Revoked => {
                    // Publishing this list deletes the client's session. Upload its KeyPackages
                    // while the session still exists, then use the dead session only for probes.
                    if let Some(n) = key_packages {
                        client.publish_key_packages(&mut ds, n)?;
                        packages_published = true;
                    }
                    ds.put_device_list(
                        &enrolled.user_id,
                        &client.signed_device_list_with(added_at, Some(added_at)),
                    )?;
                }
                DeviceListMode::None => {}
                DeviceListMode::Unlisted => {
                    ds.put_device_list(&enrolled.user_id, &client.signed_device_list_empty())?;
                }
            }
            if let Some(Backend::Remote { clients, .. }) = self.backend.as_mut() {
                clients.insert(name.to_owned(), ds);
            }
        }
        let result = match key_packages.filter(|_| !packages_published) {
            Some(n) => self
                .ds_for(&client)
                .and_then(|ds| client.publish_key_packages(ds, n)),
            None => Ok(()),
        };
        self.clients.insert(name.to_owned(), client);
        result
    }

    /// `count` new clients join `group`: each publishes one KeyPackage, the group's creator adds
    /// them at most `MAX_ADDS_PER_COMMIT` (256) to a commit, and each joins by its Welcome. A loop
    /// of `join` is not viable for 1,000 devices — each is a full commit — and the point of the
    /// scenario is that the Adds are batched.
    fn join_many(
        &mut self,
        group: &str,
        count: usize,
        community: Option<&[u8; 16]>,
        revoke: &[String],
    ) -> Result<(), TestkitError> {
        let (id, binding, creator, target) = {
            let g = self.group(group)?;
            (
                g.id.clone(),
                g.binding.clone(),
                g.creator.clone(),
                g.binding.target_id,
            )
        };
        let first = self.clients.len();
        let mut names = Vec::with_capacity(count);
        for i in 0..count {
            let name = format!("{group}-{}", first + i + 1);
            self.new_client(
                &name,
                Tier::Native,
                Kind::User,
                Some(1),
                DeviceListMode::Signed,
            )?;
            names.push(name);
        }
        if let Some(unknown) = revoke.iter().find(|r| !names.contains(r)) {
            return Err(TestkitError::Scenario(format!(
                "revoke= names {unknown}, which is not one of this storm's joiners"
            )));
        }
        let devices = names
            .iter()
            .map(|n| self.device_of(n))
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(community) = community {
            if !self.is_remote() {
                return Err(DsError::Unsupported(
                    "DsStub has no communities; use `ds <url>`".into(),
                )
                .into());
            }
            // The joiners become members of the channel's community, which is what makes them
            // eligible under the production ACL; nothing else about the channel changes.
            let users = names
                .iter()
                .map(|n| self.user_of(n).map(|u| format!("\"{}\"", u.to_hex())))
                .collect::<Result<Vec<_>, _>>()?;
            control_post(
                "/debug/channel",
                &format!(
                    "{{\"target\":\"{}\",\"visibility\":\"private\",\"mode\":\"e2ee\",\"members\":[{}]{}}}",
                    hex::encode(target),
                    users.join(","),
                    community_field(Some(community))
                ),
            )?;
        }
        if self.is_remote() && !revoke.is_empty() {
            let actor = self.device_of(&creator)?.to_hex();
            let hexes: Vec<String> = devices
                .iter()
                .map(|d| format!("\"{}\"", d.to_hex()))
                .collect();
            control_post(
                "/debug/admit-batch",
                &format!(
                    "{{\"group\":\"{}\",\"devices\":[{}]}}",
                    hex::encode(&id),
                    hexes.join(",")
                ),
            )?;
            // Mid-storm: the batch is queued and its first slice proposed; now the creator takes
            // view away from the revoked joiners, through the production overwrite route.
            for name in revoke {
                let device = self.device_of(name)?.to_hex();
                control_post(
                    "/debug/deny-view",
                    &format!(
                        "{{\"actor\":\"{actor}\",\"target\":\"{device}\",\"channel\":\"{}\"}}",
                        hex::encode(target)
                    ),
                )?;
            }
            let admitted = devices.len() - revoke.len();
            for _ in 0..admitted.div_ceil(MAX_ADDS_PER_COMMIT) {
                self.with_client(&creator, |committer, ds| committer.commit(ds, &id))?;
            }
            for name in names.iter().filter(|n| !revoke.contains(n)) {
                self.with_client(name, |joiner, ds| joiner.join_welcome(ds, &id, &binding))?;
            }
            return Ok(());
        }
        if self.is_remote() {
            // protocol/01 § Joining: "Creating a private channel … is done by the DS issuing Add
            // proposals in batches: the creator's device commits at most 256 Adds per commit".
            // The instance holds the batching (`ProposeAddBatch` keeps 256 outstanding and issues
            // the next slice when a commit applies them), so the creator commits until nothing is
            // outstanding, and the commit count is the instance's to assert.
            let hexes: Vec<String> = devices
                .iter()
                .map(|d| format!("\"{}\"", d.to_hex()))
                .collect();
            control_post(
                "/debug/admit-batch",
                &format!(
                    "{{\"group\":\"{}\",\"devices\":[{}]}}",
                    hex::encode(&id),
                    hexes.join(",")
                ),
            )?;
            for _ in 0..devices.len().div_ceil(MAX_ADDS_PER_COMMIT) {
                self.with_client(&creator, |committer, ds| committer.commit(ds, &id))?;
            }
        } else {
            for batch in devices.chunks(MAX_ADDS_PER_COMMIT) {
                self.with_client(&creator, |inviter, ds| inviter.invite_many(ds, &id, batch))?;
            }
        }
        for name in &names {
            self.with_client(name, |joiner, ds| joiner.join_welcome(ds, &id, &binding))?;
        }
        Ok(())
    }

    /// Reads the test host's `GET /debug/state` and requires `value` in the JSON array `key`.
    fn expect_listed(&mut self, key: &str, value: &str, what: &str) -> Result<(), TestkitError> {
        if !self.is_remote() {
            return Err(
                DsError::Unsupported(format!("DsStub keeps no {key}; use `ds <url>`")).into(),
            );
        }
        let body = control_get("/debug/state")?;
        let state: serde_json::Value = serde_json::from_slice(&body)
            .map_err(|e| DsError::Protocol(format!("GET /debug/state: {e}")))?;
        let listed = state
            .get(key)
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| DsError::Protocol(format!("GET /debug/state carries no {key} array")))?
            .iter()
            .any(|v| v.as_str() == Some(value));
        if listed {
            Ok(())
        } else {
            Err(TestkitError::Assertion(format!(
                "{what} ({value}) is not in the instance's {key}"
            )))
        }
    }

    /// Takes `name` out of the map, runs `f` with it and its view of the delivery service, and
    /// puts it back whatever `f` answered.
    fn with_client<T>(
        &mut self,
        name: &str,
        f: impl FnOnce(&mut TestClient, &mut dyn DeliveryService) -> Result<T, TestkitError>,
    ) -> Result<T, TestkitError> {
        let mut client = self.take(name)?;
        let result = self.ds_for(&client).and_then(|ds| f(&mut client, ds));
        self.clients.insert(name.to_owned(), client);
        result
    }

    /// `with_client`, but every call `f` makes reaches the delivery service as `uploader` — its
    /// session against an instance, its device against the stub. The client builds everything
    /// with its own keys; only the upload is someone else's. That is the `as=` probe of invariant
    /// 4's external-joiner clause: an instance must not let a device land a leaf in another's name.
    fn with_client_via<T>(
        &mut self,
        name: &str,
        uploader: &str,
        f: impl FnOnce(&mut TestClient, &mut dyn DeliveryService) -> Result<T, TestkitError>,
    ) -> Result<T, TestkitError> {
        if uploader == name {
            return self.with_client(name, f);
        }
        let uploading_device = self.device_of(uploader)?;
        let mut client = self.take(name)?;
        let result = match self.backend.as_mut() {
            None => Err(no_instance()),
            Some(Backend::Stub(stub)) => {
                stub.act_as(uploading_device);
                f(&mut client, stub.as_mut())
            }
            Some(Backend::Remote { clients, .. }) => match clients.get_mut(uploader) {
                Some(ds) => f(&mut client, ds),
                None => Err(TestkitError::Scenario(format!(
                    "{uploader} holds no session"
                ))),
            },
        };
        self.clients.insert(name.to_owned(), client);
        result
    }

    /// A commit that adds `joiner`, so a `join ... via=welcome` has a Welcome waiting. The
    /// committer is the first other client, in name order, that is a member of the group.
    ///
    /// Against an instance the Add is the INSTANCE'S, committed by that member: protocol/01's
    /// client policy refuses a member's own Add in a `text` or `call` group, so every other
    /// member would reject the commit, and "an offline device is added by a DS Add proposal
    /// carrying one of the device's KeyPackages, committed by an online member" is the join the
    /// protocol defines. The stub issues no instance proposals, so there the member adds by value.
    fn invite(&mut self, joiner: &str, group: &str) -> Result<(), TestkitError> {
        let id = self.group(group)?.id.clone();
        let device = self.device_of(joiner)?;
        let inviter_name = self
            .clients
            .iter()
            .find(|(n, c)| n.as_str() != joiner && c.is_member(&id))
            .map(|(n, _)| n.clone())
            .ok_or_else(|| TestkitError::Scenario("no client can invite".into()))?;
        if self.is_remote() {
            control_post(
                "/debug/admit",
                &format!(
                    "{{\"group\":\"{}\",\"device\":\"{}\"}}",
                    hex::encode(&id),
                    device.to_hex()
                ),
            )?;
            return self.with_client(&inviter_name, |inviter, ds| {
                inviter.sync(ds)?;
                inviter.commit(ds, &id)
            });
        }
        self.with_client(&inviter_name, |inviter, ds| inviter.invite(ds, &id, device))
    }

    fn device_of(&self, name: &str) -> Result<dilla_core::ids::DeviceId, TestkitError> {
        self.clients
            .get(name)
            .map(TestClient::device_id)
            .ok_or_else(|| TestkitError::Scenario(format!("unknown client {name}")))
    }

    fn user_of(&self, name: &str) -> Result<dilla_core::ids::UserId, TestkitError> {
        self.clients
            .get(name)
            .map(TestClient::user_id)
            .ok_or_else(|| TestkitError::Scenario(format!("unknown client {name}")))
    }

    fn take(&mut self, name: &str) -> Result<TestClient, TestkitError> {
        self.clients
            .remove(name)
            .ok_or_else(|| TestkitError::Scenario(format!("unknown client {name}")))
    }

    fn group(&self, name: &str) -> Result<&GroupRef, TestkitError> {
        self.groups
            .get(name)
            .ok_or_else(|| TestkitError::Scenario(format!("unknown group {name}")))
    }
    // ---- the media driver's way in (task 21, MD-12) ----

    /// Parses one scenario statement and runs it, exactly as a `.scn` line would run.
    pub fn exec_line(&mut self, line: &str) -> Result<(), TestkitError> {
        let scenario = crate::parse(line, "media-driver")
            .map_err(|e| TestkitError::Scenario(e.to_string()))?;
        for stmt in &scenario.stmts {
            self.exec(stmt)?;
        }
        Ok(())
    }

    /// The id the instance gave the group a `group <name> …` statement registered.
    pub fn group_id(&self, name: &str) -> Result<Vec<u8>, TestkitError> {
        Ok(self.group(name)?.id.clone())
    }

    /// `client`'s current epoch in the group named `group`.
    pub fn epoch_of(&self, client: &str, group: &str) -> Result<u64, TestkitError> {
        let id = &self.group(group)?.id;
        self.clients
            .get(client)
            .ok_or_else(|| TestkitError::Scenario(format!("unknown client {client}")))?
            .epoch_of(id)
            .ok_or_else(|| {
                TestkitError::Scenario(format!("{client} holds no state for group {group}"))
            })
    }

    pub fn device_hex(&self, client: &str) -> Result<String, TestkitError> {
        Ok(self.device_of(client)?.to_hex())
    }

    /// Runs `f` with `client` and its view of the delivery service, as a statement does.
    pub fn with_member<T>(
        &mut self,
        client: &str,
        f: impl FnOnce(&mut TestClient, &mut dyn DeliveryService) -> Result<T, TestkitError>,
    ) -> Result<T, TestkitError> {
        self.with_client(client, f)
    }

    /// Puts `next` and its own `/v1` session in `client`'s place and hands back the device it replaces. The web-driver's
    /// `rotate_umk` uses it: the replacement leaf is the peer's acting device from then on. `next` carries `client`'s name,
    /// which is how a remote scenario finds a client's session.
    pub fn replace_member(
        &mut self,
        client: &str,
        next: TestClient,
        session: HttpDs,
    ) -> Result<(TestClient, HttpDs), TestkitError> {
        if next.name() != client {
            return Err(TestkitError::Scenario(format!(
                "{} cannot stand in for {client}",
                next.name()
            )));
        }
        let Some(Backend::Remote { clients, .. }) = self.backend.as_mut() else {
            return Err(TestkitError::Scenario(
                "a member replacement needs `--ds <url>`: the stub has no /v1 routes".into(),
            ));
        };
        if !clients.contains_key(client) || !self.clients.contains_key(client) {
            return Err(TestkitError::Scenario(format!("{client} holds no session")));
        }
        let old_session = clients
            .insert(client.to_owned(), session)
            .expect("checked above");
        let old = self
            .clients
            .insert(client.to_owned(), next)
            .expect("checked above");
        Ok((old, old_session))
    }

    /// Runs `f` with `client`'s own `/v1` session: the call routes are no `DeliveryService` call.
    pub fn with_session<T>(
        &mut self,
        client: &str,
        f: impl FnOnce(&TestClient, &mut HttpDs) -> Result<T, TestkitError>,
    ) -> Result<T, TestkitError> {
        let taken = self.take(client)?;
        let result = match self.backend.as_mut() {
            Some(Backend::Remote { clients, .. }) => match clients.get_mut(client) {
                Some(ds) => f(&taken, ds),
                None => Err(TestkitError::Scenario(format!("{client} holds no session"))),
            },
            _ => Err(TestkitError::Scenario(
                "a session call needs `--ds <url>`: the stub has no /v1 routes".into(),
            )),
        };
        self.clients.insert(client.to_owned(), taken);
        result
    }
}

/// How long `expect_not_played` keeps syncing after the play arrived and was dropped.
const NOT_PLAYED_SETTLE: Duration = Duration::from_millis(500);

/// Wire 8: the soundboard statements (protocol/02 § Testkit scenario DSL). Every one needs an instance: the stub keeps
/// no communities, references or calls. The runner is each client's receiver: it applies protocol/04's receiver rules
/// that need no clock (an add's signature under the uploader device's DSK, its asset id, its live confirmed reference
/// by that device; a remove hint read against the reference list; a snapshot's records each as an add) and the play
/// rule that the sound is in the receiver's catalog. A client answers another device's snapshot request with its
/// catalog when it holds one.
impl Runner {
    fn need_remote(&self, what: &str) -> Result<(), TestkitError> {
        if self.is_remote() {
            Ok(())
        } else {
            Err(DsError::Unsupported(format!(
                "DsStub has no communities, asset references or calls ({what}); use `ds <url>`"
            ))
            .into())
        }
    }

    fn community(&self, name: &str) -> Result<&CommunityRef, TestkitError> {
        self.communities
            .get(name)
            .ok_or_else(|| TestkitError::Scenario(format!("unknown community {name}")))
    }

    /// Runs `f` with `name`'s own `/v1` session.
    fn with_http<T>(
        &mut self,
        name: &str,
        f: impl FnOnce(&mut TestClient, &mut HttpDs) -> Result<T, TestkitError>,
    ) -> Result<T, TestkitError> {
        let mut client = self.take(name)?;
        let result = match self.backend.as_mut() {
            Some(Backend::Remote { clients, .. }) => match clients.get_mut(name) {
                Some(ds) => f(&mut client, ds),
                None => Err(TestkitError::Scenario(format!("{name} holds no session"))),
            },
            _ => Err(DsError::Unsupported("asset statements need `ds <url>`".into()).into()),
        };
        self.clients.insert(name.to_owned(), client);
        result
    }

    /// A 16-byte id for `what`, fixed by the runner's seed.
    fn derived_id(&self, what: &[u8]) -> [u8; 16] {
        let mut hash = Sha256::new();
        hash.update(b"dilla-testkit");
        hash.update(self.seed.to_be_bytes());
        hash.update(what);
        let digest: [u8; 32] = hash.finalize().into();
        let mut id = [0u8; 16];
        id.copy_from_slice(&digest[..16]);
        id
    }

    fn make_community(
        &mut self,
        name: &str,
        owner: &str,
        members: &[String],
    ) -> Result<(), TestkitError> {
        self.need_remote("community")?;
        if let Some(c) = self.communities.get(name) {
            if c.owner != owner {
                return Err(TestkitError::Scenario(format!(
                    "community {name} is owned by {}",
                    c.owner
                )));
            }
        } else {
            let (id, voice) = self.with_http(owner, |_, ds| {
                let id = ds.create_community(name)?;
                let (voice, _, _) = ds.create_channel(&id, 1, "room")?;
                Ok((id, voice))
            })?;
            self.communities.insert(
                name.to_owned(),
                CommunityRef {
                    id,
                    voice,
                    owner: owner.to_owned(),
                },
            );
        }
        if members.is_empty() {
            return Ok(());
        }
        let id = self.community(name)?.id;
        let mut ids = Vec::new();
        for m in members.iter().chain(std::iter::once(&owner.to_owned())) {
            ids.push(self.device_of(m)?.to_hex());
            ids.push(self.user_of(m)?.to_hex());
        }
        note_ids(&ids)?;
        let count = members.len() as u64;
        let code = self.with_http(owner, |_, ds| Ok(ds.create_invite(&id, count, 3600)?))?;
        for m in members {
            self.with_http(m, |_, ds| Ok(ds.join_community(&id, &code)?))?;
        }
        Ok(())
    }

    fn make_assets_group(
        &mut self,
        name: &str,
        community: &str,
        creator: &str,
    ) -> Result<(), TestkitError> {
        self.need_remote("assets_group")?;
        let c = self.community(community)?.id;
        if let Some(open) = self.with_http(creator, |_, ds| Ok(ds.get_assets_group(&c)?))? {
            return Err(TestkitError::Scenario(format!(
                "community {community} already has an assets group ({})",
                hex::encode(open)
            )));
        }
        let binding = DillaBinding {
            v: 1,
            instance_id: self.instance_id,
            community_id: Some(CommunityId::from_bytes(c)),
            target_id: c,
            kind: GroupKind::Assets,
            policy_version: 1,
            e2ee_version: 1,
            media_version: GroupKind::Assets.media_version(),
        };
        let senders = self
            .external_sender
            .clone()
            .map(|key| external_senders(key.into(), &self.instance_id));
        let id = self.derived_id(format!("assets group {name}").as_bytes());
        // The instance proposes an Add of every other member device at registration; `join <member> <group>` has
        // the creator commit it and the member join by its Welcome.
        let group = self.with_client(creator, |client, ds| {
            client.create_group_as(ds, &id, binding.clone(), senders)
        })?;
        self.catalogs
            .insert((creator.to_owned(), group.clone()), BTreeMap::new());
        self.groups.insert(
            name.to_owned(),
            GroupRef {
                id: group,
                binding,
                creator: creator.to_owned(),
            },
        );
        Ok(())
    }

    fn start_community_call(
        &mut self,
        name: &str,
        community: &str,
        creator: &str,
    ) -> Result<(), TestkitError> {
        self.need_remote("call_start")?;
        let (c, voice) = {
            let r = self.community(community)?;
            (r.id, r.voice)
        };
        let binding = DillaBinding {
            v: 1,
            instance_id: self.instance_id,
            community_id: Some(CommunityId::from_bytes(c)),
            target_id: voice,
            kind: GroupKind::Call,
            policy_version: 1,
            e2ee_version: 1,
            media_version: GroupKind::Call.media_version(),
        };
        let senders = self
            .external_sender
            .clone()
            .map(|key| external_senders(key.into(), &self.instance_id));
        let id = self.derived_id(format!("call group {name}").as_bytes());
        // The call is keyed by its group (protocol/09 § Calls): the group is registered first, then the call starts on it
        // with the creator's leaf current.
        let group = self.with_client(creator, |client, ds| {
            client.create_group_as(ds, &id, binding.clone(), senders)
        })?;
        self.with_http(creator, |_, ds| {
            ds.start_call(&voice, "")?;
            Ok(())
        })?;
        self.groups.insert(
            name.to_owned(),
            GroupRef {
                id: group,
                binding,
                creator: creator.to_owned(),
            },
        );
        Ok(())
    }

    /// The community of the assets or call group `group`.
    fn community_of(&self, group: &str) -> Result<[u8; 16], TestkitError> {
        self.group(group)?
            .binding
            .community_id
            .map(|c| *c.as_bytes())
            .ok_or_else(|| TestkitError::Scenario(format!("{group} is bound to no community")))
    }

    fn asset_add(&mut self, client: &str, group: &str, sound: &str) -> Result<(), TestkitError> {
        self.need_remote("asset_add")?;
        if self.sounds.contains_key(sound) {
            return Err(TestkitError::Scenario(format!(
                "the scenario already added a sound named {sound}"
            )));
        }
        let community = self.community_of(group)?;
        let id = self.group(group)?.id.clone();
        let clip = test_clip();
        let key: [u8; 32] = {
            let mut h = Sha256::new();
            h.update(self.derived_id(format!("sound key {sound}").as_bytes()));
            h.finalize().into()
        };
        let mut nonce = [0u8; 12];
        nonce.copy_from_slice(&self.derived_id(format!("sound nonce {sound}").as_bytes())[..12]);
        let stored = seal_sound(&key, &nonce, &clip);
        let blob_id = dilla_core::attachment::blob_id(&stored);
        let created_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
            .unwrap_or(0);
        let device = *self.device_of(client)?.as_bytes();
        let mut record = AssetRecord {
            asset_id: derive_asset_id(&community, &blob_id),
            kind: ASSET_KIND_SOUND,
            blob_id,
            key,
            nonce,
            size: clip.len() as u64,
            meta: AssetMeta::Sound(SoundMeta {
                name: sound.to_owned(),
                icon: String::new(),
                duration_ms: 250,
                format: FORMAT_WAV_PCM16_MONO_48K,
            }),
            uploader_device: device,
            created_ms,
            sig: [0; 64],
        };
        let signed = record.clone();
        let record = self.with_http(client, move |c, ds| {
            record.sig = c.sign_with_dsk(&signing_bytes(&community, &signed));
            ds.put_asset(&community, &blob_id, &stored)?;
            ds.confirm_asset(&community, &blob_id)?;
            Ok(record)
        })?;
        let add = encode_op(&AssetOp::Add(record.clone()));
        self.with_client(client, |c, ds| {
            c.send_raw(ds, &id, &add, AAD_ASSET_MLS, 5).map(|_| ())
        })?;
        // The uploader holds its own sound from the add.
        self.catalogs
            .entry((client.to_owned(), id))
            .or_default()
            .insert(record.asset_id, record.clone());
        note_ids(&[
            hex::encode(record.asset_id),
            hex::encode(record.blob_id),
            hex::encode(device),
            self.user_of(client)?.to_hex(),
        ])?;
        self.sounds
            .insert(sound.to_owned(), SoundRef { community, record });
        Ok(())
    }

    fn sound(&self, name: &str) -> Result<&SoundRef, TestkitError> {
        self.sounds
            .get(name)
            .ok_or_else(|| TestkitError::Scenario(format!("unknown sound {name}")))
    }

    fn asset_remove(&mut self, client: &str, group: &str, sound: &str) -> Result<(), TestkitError> {
        self.need_remote("asset_remove")?;
        let (community, asset_id, blob_id) = {
            let s = self.sound(sound)?;
            (s.community, s.record.asset_id, s.record.blob_id)
        };
        let id = self.group(group)?.id.clone();
        self.with_http(client, |_, ds| Ok(ds.delete_asset(&community, &blob_id)?))?;
        let hint = encode_op(&AssetOp::Remove {
            asset_id,
            kind: ASSET_KIND_SOUND,
            user: None,
        });
        self.with_client(client, |c, ds| {
            c.send_raw(ds, &id, &hint, AAD_ASSET_MLS, 5).map(|_| ())
        })?;
        if let Some(k) = self.catalogs.get_mut(&(client.to_owned(), id)) {
            k.remove(&asset_id);
        }
        Ok(())
    }

    fn play(&mut self, client: &str, call: &str, sound: &str) -> Result<(), TestkitError> {
        self.need_remote("play")?;
        let asset_id = self.sound(sound)?.record.asset_id;
        let id = self.group(call)?.id.clone();
        self.plays_sent += 1;
        let play_id = self.derived_id(format!("play {}", self.plays_sent).as_bytes());
        let sent_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
            .unwrap_or(0);
        let payload = encode_play(&PlayPayload {
            op: PlayOp::Play,
            play_id,
            asset_id: Some(asset_id),
            sent_ms,
        });
        self.last_play.insert(sound.to_owned(), play_id);
        note_ids(&[
            hex::encode(play_id),
            self.device_of(client)?.to_hex(),
            self.user_of(client)?.to_hex(),
        ])?;
        self.with_client(client, |c, ds| {
            c.send_raw(ds, &id, &payload, AAD_PLAY_MLS, 3).map(|_| ())
        })
    }

    /// Syncs `name` and applies the raw messages it received.
    fn pump(&mut self, name: &str) -> Result<(), TestkitError> {
        let raws = self.with_client(name, |c, ds| {
            c.sync(ds)?;
            Ok(c.take_raw())
        })?;
        for raw in raws {
            self.receive(name, raw)?;
        }
        Ok(())
    }

    /// The assets group or call group whose id is `id`.
    fn group_by_id(&self, id: &[u8]) -> Option<&GroupRef> {
        self.groups.values().find(|g| g.id == id)
    }

    /// The DSK of the device `device`, among the scenario's clients.
    fn dsk_of(&self, device: &[u8; 16]) -> Option<[u8; 32]> {
        self.clients
            .values()
            .find(|c| c.device_id().as_bytes() == device)
            .map(TestClient::dsk_public)
    }

    /// Whether `record` is acceptable to `name` now: it verifies, its id is derived, and the community's reference list
    /// holds its blob, confirmed and uploaded by its device.
    fn acceptable(
        &mut self,
        name: &str,
        community: &[u8; 16],
        record: &AssetRecord,
    ) -> Result<bool, TestkitError> {
        if check_asset_id(community, record).is_err() {
            return Ok(false);
        }
        let Some(dsk) = self.dsk_of(&record.uploader_device) else {
            return Ok(false);
        };
        if !record_verifies(community, record, &dsk) {
            return Ok(false);
        }
        let refs = self.with_http(name, |_, ds| Ok(ds.list_assets(community)?))?;
        Ok(refs.iter().any(|r| {
            r.blob_id == record.blob_id
                && r.confirmed
                && r.uploader_device == record.uploader_device
        }))
    }

    fn receive(&mut self, name: &str, raw: crate::RawReceived) -> Result<(), TestkitError> {
        let Some(group) = self.group_by_id(&raw.group_id) else {
            return Ok(());
        };
        let (kind, community) = (
            group.binding.kind,
            group.binding.community_id.map(|c| *c.as_bytes()),
        );
        let Some(community) = community else {
            return Ok(());
        };
        let key = (name.to_owned(), raw.group_id.clone());
        match kind {
            GroupKind::Assets if raw.aad == AAD_ASSET_MLS => {
                let Ok(op) = decode_op(&raw.plaintext) else {
                    return Ok(());
                };
                match op {
                    AssetOp::Add(record) => {
                        // An add comes from its uploader's own device.
                        if raw.sender.as_bytes() == &record.uploader_device
                            && self.acceptable(name, &community, &record)?
                        {
                            self.catalogs
                                .entry(key)
                                .or_default()
                                .insert(record.asset_id, record);
                        }
                    }
                    AssetOp::Snapshot { records, .. } => {
                        for record in records {
                            if self.acceptable(name, &community, &record)? {
                                self.catalogs
                                    .entry(key.clone())
                                    .or_default()
                                    .insert(record.asset_id, record);
                            }
                        }
                    }
                    AssetOp::Remove { .. } => {
                        // A hint: the reference list says what is gone.
                        let refs = self.with_http(name, |_, ds| Ok(ds.list_assets(&community)?))?;
                        if let Some(k) = self.catalogs.get_mut(&key) {
                            k.retain(|_, r| refs.iter().any(|x| x.blob_id == r.blob_id));
                        }
                    }
                    // Profile-picture records (wire 9) are not part of a sound catalog.
                    AssetOp::RecordsRequest { .. } | AssetOp::Records { .. } => {}
                    AssetOp::Request { for_device } => {
                        let own = *self.device_of(name)?.as_bytes();
                        let records: Vec<AssetRecord> = self
                            .catalogs
                            .get(&key)
                            .map(|k| k.values().cloned().collect())
                            .unwrap_or_default();
                        if for_device != own && !records.is_empty() {
                            let group_id = raw.group_id.clone();
                            self.with_client(name, |c, ds| {
                                let epoch = c.epoch_of(&group_id).unwrap_or(0);
                                let snapshot = encode_op(&AssetOp::Snapshot {
                                    epoch,
                                    part: 0,
                                    parts: 1,
                                    records,
                                });
                                c.send_raw(ds, &group_id, &snapshot, AAD_ASSET_MLS, 5)
                                    .map(|_| ())
                            })?;
                        }
                    }
                }
            }
            GroupKind::Call if raw.aad == AAD_PLAY_MLS && raw.class == Some(3) => {
                let Ok(play) = decode_play(&raw.plaintext) else {
                    return Ok(());
                };
                let Some(asset) = play.asset_id else {
                    return Ok(());
                };
                self.received
                    .entry(name.to_owned())
                    .or_default()
                    .insert(play.play_id);
                // Rule 5: the sound is in this receiver's catalog of the call's community.
                let held = self.groups.values().any(|g| {
                    g.binding.kind == GroupKind::Assets
                        && g.binding.community_id.map(|c| *c.as_bytes()) == Some(community)
                        && self
                            .catalogs
                            .get(&(name.to_owned(), g.id.clone()))
                            .is_some_and(|k| k.contains_key(&asset))
                });
                if held {
                    self.heard
                        .entry(name.to_owned())
                        .or_default()
                        .insert(play.play_id);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// The names of the sounds in `name`'s catalog of `group`.
    fn catalog_names(&self, name: &str, group: &[u8]) -> BTreeSet<String> {
        self.catalogs
            .get(&(name.to_owned(), group.to_vec()))
            .map(|k| {
                k.values()
                    .filter_map(|r| r.meta.sound().map(|m| m.name.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn expect_catalog(
        &mut self,
        client: &str,
        group: &str,
        sounds: &[String],
    ) -> Result<(), TestkitError> {
        self.need_remote("expect_catalog")?;
        let id = self.group(group)?.id.clone();
        let want: BTreeSet<String> = sounds.iter().cloned().collect();
        let deadline = Instant::now() + Self::EXPECT_WAIT;
        loop {
            self.pump(client)?;
            let have = self.catalog_names(client, &id);
            if have == want {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(TestkitError::Assertion(format!(
                    "{client}'s catalog of {group} is {have:?}, not {want:?}, after {:?}",
                    Self::EXPECT_WAIT
                )));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// `expect_played` (`from` set) or `expect_not_played` of the last `play` of `sound`.
    fn expect_played(
        &mut self,
        client: &str,
        call: &str,
        sound: &str,
        from: Option<&String>,
    ) -> Result<(), TestkitError> {
        self.need_remote("expect_played")?;
        self.group(call)?;
        let play_id = *self
            .last_play
            .get(sound)
            .ok_or_else(|| TestkitError::Scenario(format!("no play of {sound} was sent")))?;
        if let Some(from) = from {
            self.device_of(from)?;
        }
        let deadline = Instant::now() + Self::EXPECT_WAIT;
        loop {
            self.pump(client)?;
            let heard = self.heard.get(client).is_some_and(|h| h.contains(&play_id));
            let received = self
                .received
                .get(client)
                .is_some_and(|h| h.contains(&play_id));
            match (from.is_some(), heard, received) {
                (true, true, _) => return Ok(()),
                (false, true, _) => {
                    return Err(TestkitError::Assertion(format!(
                        "{client} accepted the last play of {sound}"
                    )));
                }
                // Received, and dropped: what `expect_not_played` asks. It keeps syncing a moment longer, so a play
                // accepted late (it is not: acceptance is decided on receipt) would still fail it.
                (false, false, true) => {
                    std::thread::sleep(NOT_PLAYED_SETTLE);
                    self.pump(client)?;
                    if self.heard.get(client).is_some_and(|h| h.contains(&play_id)) {
                        return Err(TestkitError::Assertion(format!(
                            "{client} accepted the last play of {sound}"
                        )));
                    }
                    return Ok(());
                }
                _ => {}
            }
            if Instant::now() >= deadline {
                return Err(TestkitError::Assertion(format!(
                    "{client} never received the last play of {sound} after {:?}",
                    Self::EXPECT_WAIT
                )));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// The log check (soundboard plan Task 11): with `DILLA_TESTKIT_IDS=<file>` set, every user, device, asset, blob and
/// play id the soundboard statements use is appended to that file (hex, one per line), never printed, so a `grep` of a
/// run's captured instance log for each of them must find nothing.
fn note_ids(ids: &[String]) -> Result<(), TestkitError> {
    note_ids_to(std::env::var_os("DILLA_TESTKIT_IDS"), ids)
}

/// [`note_ids`] into `path`, if any.
fn note_ids_to(path: Option<std::ffi::OsString>, ids: &[String]) -> Result<(), TestkitError> {
    let Some(path) = path else {
        return Ok(());
    };
    use std::io::Write;
    // A run asked for the id file and cannot have it: the log check it feeds would pass on nothing, so the step fails.
    let fail = |e: std::io::Error| TestkitError::Scenario(format!("DILLA_TESTKIT_IDS: {e}"));
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(fail)?;
    for id in ids {
        writeln!(f, "{id}").map_err(fail)?;
    }
    Ok(())
}

/// A short canonical clip (RIFF, PCM16, mono, 48 kHz): 250 ms of a square tone. Nothing in a scenario plays it; the
/// instance stores its ciphertext.
fn test_clip() -> Vec<u8> {
    const SAMPLES: u32 = 12_000;
    let data = SAMPLES * 2;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&48_000u32.to_le_bytes());
    out.extend_from_slice(&96_000u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for i in 0..SAMPLES {
        let v: i16 = if (i / 60) % 2 == 0 { 3000 } else { -3000 };
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn no_instance() -> TestkitError {
    TestkitError::Scenario("no `instance` statement yet".into())
}

/// The client a statement acts as, which is whose frames a following `expect_frame` reads.
fn actor_of(stmt: &Stmt) -> Option<&str> {
    match stmt {
        Stmt::Client { name, .. } => Some(name),
        Stmt::Group { creator, .. } => Some(creator),
        Stmt::Join { client, .. }
        | Stmt::Send { client, .. }
        | Stmt::SendBadCommitment { client, .. }
        | Stmt::ExpectDecrypts { client, .. }
        | Stmt::Sync { client }
        | Stmt::GoOffline { client }
        | Stmt::GoOnline { client }
        | Stmt::Resync { client, .. }
        | Stmt::ForkReport { client, .. }
        | Stmt::Heal { client, .. }
        | Stmt::AckCommit { client }
        | Stmt::Leave { client, .. }
        | Stmt::PublishKeyPackages { client, .. }
        | Stmt::AssetAdd { client, .. }
        | Stmt::AssetRemove { client, .. }
        | Stmt::Play { client, .. }
        | Stmt::ExpectCatalog { client, .. }
        | Stmt::ExpectPlayed { client, .. }
        | Stmt::ExpectNotPlayed { client, .. } => Some(client),
        Stmt::Community { owner, .. } => Some(owner),
        Stmt::AssetsGroup { creator, .. } | Stmt::CallStart { creator, .. } => Some(creator),
        Stmt::Remove { actor, .. }
        | Stmt::Kick { actor, .. }
        | Stmt::Commit { actor, .. }
        | Stmt::ExpectDecryptsAll { actor } => Some(actor),
        Stmt::ExpectReject { inner, .. } => actor_of(inner),
        _ => None,
    }
}

/// `,"community":"<hex>"` for a control body when a statement names a community, else nothing.
fn community_field(community: Option<&[u8; 16]>) -> String {
    community.map_or_else(String::new, |c| {
        format!(",\"community\":\"{}\"", hex::encode(c))
    })
}

/// A JSON string literal, for the one free-text value the control bodies carry.
fn json_string(s: &str) -> String {
    serde_json::Value::String(s.to_owned()).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_file_that_cannot_be_written_fails_the_step() {
        // A directory is not a file it can append to.
        let dir = std::env::temp_dir();
        let err = note_ids_to(Some(dir.into_os_string()), &["00".into()]).unwrap_err();
        assert!(matches!(err, TestkitError::Scenario(m) if m.starts_with("DILLA_TESTKIT_IDS")));
        // No file asked for: nothing to write, no failure.
        note_ids_to(None, &["00".into()]).unwrap();
    }
}
