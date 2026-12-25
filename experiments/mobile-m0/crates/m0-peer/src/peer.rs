//! The desktop the client under test talks to, and the people around it. Its operations, one JSON line each:
//!
//! | Operation | What it does |
//! |---|---|
//! | `setup` | the accounts, a server with one channel, and the phone's secrets file |
//! | `send` `n` | sends n messages; answers when the server has them |
//! | `wait` `n` | waits until n more messages of other people are shown than earlier waits counted |
//! | `edit` `n`, `delete` `n` | changes its own messages: the oldest and the newest in turn |
//! | `add_member`, `remove_member` | one joins, another is removed; answers when the group's epoch has moved |
//! | `ledger` | `entries`: what it shows |
//! | `compare` `shown` | its ledger against the client's: the verdict, both ways |

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dilla_client::features::signup::NewChannelKind;
use dilla_client::seams::Keychain;
use dilla_client::state::{CommunityId, MessageId, TimelineItemState, UserId};
use dilla_client::testing::host::{PASSWORD, Person, sign_up_at};
use serde_json::{Value, json};

use crate::device::{Device, WAIT, called, start, until};
use crate::{Answer, code, ledger, read_json, write_private};

pub struct Peer {
    world: Value,
    /// The world file's folder, under `$M0_OUT/state`: the stores go to `peer/`, the phone's secrets to `phone.json`.
    dir: PathBuf,
    /// After `setup`.
    set: Option<Set>,
}

struct Set {
    desk: Device,
    community: CommunityId,
    invite: String,
    /// In the channel from the start, until `remove_member`.
    leaver: Option<(Device, UserId)>,
    /// Has an account only, until `add_member`.
    joiner: Option<Person>,
    joined: Option<Device>,
    /// The desktop's own messages that nothing has changed yet, oldest first.
    own: VecDeque<MessageId>,
    /// The messages of others that earlier waits counted.
    waited: usize,
}

impl Peer {
    pub fn new(world_file: &Path) -> Result<Self, String> {
        let state = PathBuf::from(std::env::var_os("M0_OUT").ok_or("E_NO_M0_OUT")?).join("state");
        let state = state.canonicalize().map_err(|_| "E_NO_STATE")?;
        let file = world_file.canonicalize().map_err(|_| "E_FILE")?;
        let dir = file.parent().ok_or("E_FILE")?.to_path_buf();
        if !dir.starts_with(&state) || dir == state {
            return Err("E_WORLD_OUTSIDE_STATE".to_owned());
        }
        Ok(Self {
            world: read_json(&file)?,
            dir,
            set: None,
        })
    }

    pub async fn run(&mut self, op: &str, line: &Value) -> Answer {
        if op == "setup" {
            if self.set.is_some() {
                return Err("E_SET_UP_ALREADY".to_owned());
            }
            self.set = Some(self.setup().await?);
            return Ok(json!({}));
        }
        let set = self.set.as_mut().ok_or("E_NOT_SET_UP")?;
        let n = || {
            line["n"]
                .as_u64()
                .filter(|n| *n > 0)
                .ok_or_else(|| "E_BAD_LINE".to_owned())
        };
        match op {
            "send" => {
                set.own.extend(set.desk.send(n()?).await?);
                Ok(json!({}))
            }
            "wait" => set.wait(n()? as usize).await,
            "edit" => set.change(n()?, true).await,
            "delete" => set.change(n()?, false).await,
            "add_member" => set.add_member().await,
            "remove_member" => set.remove_member().await,
            "ledger" => Ok(json!({ "entries": ledger::to_json(&set.desk.ledger().await?) })),
            "compare" => {
                let shown = ledger::from_json(&line["shown"]).ok_or("E_BAD_LEDGER")?;
                let sent = set.desk.ledger().await?;
                let v = ledger::compare(&sent, &shown);
                let back = ledger::compare(&shown, &sent);
                Ok(json!({
                    "sent": sent.len(), "missing": v.missing, "doubled": v.doubled, "out_of_order": v.out_of_order,
                    // Shown by the client and unknown to the desktop.
                    "unknown": back.missing, "clean": v.clean() && back.missing == 0,
                }))
            }
            _ => Err("E_BAD_LINE".to_owned()),
        }
    }

    async fn setup(&self) -> Result<Set, String> {
        let text = |v: &Value| v.as_str().map(str::to_owned).ok_or("E_BAD_WORLD");
        let public = text(&self.world["public"])?;
        let control = text(&self.world["control"])?;
        // The host's last invite is the one for many accounts (testing/host.rs uses the same).
        let invites = self.world["invites"].as_array().ok_or("E_BAD_WORLD")?;
        let invite = text(invites.last().ok_or("E_BAD_WORLD")?)?;
        let mut people = Vec::new();
        for name in ["desktop", "phone", "leaver", "joiner"] {
            let root = self.dir.join("peer").join(name);
            people.push(sign_up_at(&public, &control, &root, &invite, name, name).await);
        }
        let [desktop, phone, leaver, joiner] =
            <[Person; 4]>::try_from(people).map_err(|_| "E_OTHER")?;

        let client = start(desktop.cfg.clone(), keys(&desktop)).await?;
        let onboarding = client.onboarding();
        let community = onboarding
            .create_server("test")
            .await
            .map_err(|e| code(&e.code))?;
        client.refresh();
        until(&client, |s| s.communities.iter().any(|c| c.id == community)).await?;
        onboarding
            .create_channel(community, NewChannelKind::Text, "general", None, &[])
            .await
            .map_err(|e| code(&e.code))?;
        client.refresh();
        let desk = Device::open(client).await?;
        let invite = onboarding
            .create_invite(community)
            .await
            .map_err(|e| code(&e.code))?
            .code;

        // The phone's account joins on its first device, which then stops: the client under test is its second device.
        join(&phone, &invite).await?.stop();
        let left = Device::open(join(&leaver, &invite).await?).await?;
        let set = Set {
            desk,
            community,
            invite,
            leaver: Some((left, UserId(leaver.user_id))),
            joiner: Some(joiner),
            joined: None,
            own: VecDeque::new(),
            waited: 0,
        };
        // `totp_last` is the last 30-second counter the server took a code for: it takes no code twice.
        let secrets = json!({
            "server": public, "username": phone.username, "password": PASSWORD, "recovery_key": phone.recovery_key,
            "totp_secret": phone.totp_secret, "totp_last": phone.totp_last,
        });
        write_private(&self.dir.join("phone.json"), secrets.to_string().as_bytes())
            .map_err(|_| "E_FILE")?;
        Ok(set)
    }
}

impl Set {
    async fn wait(&mut self, n: usize) -> Answer {
        let want = self.waited + n;
        let others = |s: &_| {
            let shown = |i: &&dilla_client::state::TimelineItem| {
                !i.own && i.seq.is_some() && i.state == TimelineItemState::Ok
            };
            self.desk.items(s).iter().filter(shown).count()
        };
        until(&self.desk.client, |s| others(s) >= want).await?;
        self.waited = want;
        Ok(json!({}))
    }

    /// Edits or deletes `n` of its own messages, and waits until it shows the change as the server's.
    async fn change(&mut self, n: u64, edit: bool) -> Answer {
        let messages = self.desk.client.messages();
        for i in 0..n {
            let id = if i % 2 == u64::from(edit) {
                self.own.pop_back()
            } else {
                self.own.pop_front()
            }
            .ok_or("E_NOTHING_TO_CHANGE")?;
            if edit {
                called!(messages.edit(self.desk.channel, id, "edited".to_owned()))?;
            } else {
                called!(messages.delete(self.desk.channel, id))?;
            }
            self.desk
                .item(id, |i| {
                    i.actions.is_empty()
                        && if edit {
                            i.edited
                        } else {
                            i.state == TimelineItemState::Deleted
                        }
                })
                .await?;
        }
        Ok(json!({}))
    }

    async fn add_member(&mut self) -> Answer {
        let person = self.joiner.take().ok_or("E_JOINED_ALREADY")?;
        let before = self.desk.epoch().await?;
        self.joined = Some(Device::open(join(&person, &self.invite).await?).await?);
        self.epoch_moved(before).await
    }

    async fn remove_member(&mut self) -> Answer {
        let (device, user) = self.leaver.take().ok_or("E_REMOVED_ALREADY")?;
        let before = self.desk.epoch().await?;
        self.desk
            .client
            .moderation()
            .kick(self.community, user)
            .await
            .map_err(|e| code(&e.code))?;
        let answer = self.epoch_moved(before).await;
        device.client.stop();
        answer
    }

    /// Waits until the desktop's group is past the epoch `before`, so the client under test has a key change to follow.
    async fn epoch_moved(&self, before: u64) -> Answer {
        let end = tokio::time::Instant::now() + WAIT;
        while self.desk.epoch().await? <= before {
            if tokio::time::Instant::now() > end {
                return Err("E_EPOCH_STILL".to_owned());
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
        Ok(json!({}))
    }
}

fn keys(person: &Person) -> Arc<dyn Keychain> {
    person.kc.clone()
}

async fn join(person: &Person, invite: &str) -> Result<dilla_client::Client, String> {
    let client = start(person.cfg.clone(), keys(person)).await?;
    client
        .onboarding()
        .join(invite)
        .await
        .map_err(|e| code(&e.code))?;
    client.refresh();
    Ok(client)
}
