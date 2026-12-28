//! The desktop the client under test talks to, and the people around it. Its operations, one JSON line each:
//!
//! | Operation | What it does |
//! |---|---|
//! | `setup` | the accounts, a server with one channel, and the phone's secrets file |
//! | `send` `n` | sends n messages; answers when the server has them. `other`: true lets another member send them |
//! | `wait` `n` | waits until n more messages of other people are shown than earlier waits counted |
//! | `edit` `which`, `delete` `which` | changes its own `oldest` or `newest` message that nothing has changed yet. `untold`: true, and `compare` hears nothing of the deletion |
//! | `remove` `which` | as a moderator, removes the `oldest` or `newest` message of somebody else that is not deleted yet |
//! | `moderator` `name` | somebody new joins with that name and gets the right to remove |
//! | `remove` `by` | that moderator removes a new message of an ordinary member's and is put out; with `device`: `new` from a second device |
//! | `add_member`, `remove_member` | one joins, another is removed; answers when the group's epoch has moved |
//! | `ledger` | `entries`: what it shows |
//! | `compare` `shown` | its ledger against the client's: the verdict. What was sent and deleted in one watch may be missing |
//! | `present`, `absent` | waits until the server lists the phone's account as connected, or as not |
//! | `watch` | `absent`, and from then on asks the server every second |
//! | `sighted` | `at`: when the watch first saw the phone connected, in Unix milliseconds, or null |
//! | `watched` | ends it: `samples` answers of the server, how often the phone was `seen` in them, `failed` looks, and `gap_ms`, the longest time without an answer |
//!
//! Built with the feature `calls`, the server has a voice channel too, and `m0_peer::call` has the operations of a call.
//!
//! The phone's account has one running device, the client under test, so the account's presence is that device's. It is
//! the presence of a gateway connection: who only fetches over HTTP, or has set the account invisible, reads as absent.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dilla_client::features::moderation::{Refusal, Removal};
use dilla_client::features::roles::perm::MANAGE_MESSAGES;
use dilla_client::features::roles::viewer_channel_bits;
use dilla_client::features::signup::NewChannelKind;
use dilla_client::seams::Keychain;
use dilla_client::state::members::Presence;
use dilla_client::state::{CommunityId, MessageId, TimelineItemState, UserId};
use dilla_client::testing::host::{PASSWORD, Person, sign_up_at};
use serde_json::{Value, json};
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;

use crate::device::{Device, WAIT, called, second_device, start, until};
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
    phone: UserId,
    watch: Option<(oneshot::Sender<()>, JoinHandle<()>, Arc<Mutex<Watched>>)>,
    /// How many edits were made: each has a text of its own.
    edits: u32,
    invite: String,
    /// In the channel from the start, until `remove_member`.
    leaver: Option<(Device, UserId)>,
    /// Has an account only, until `add_member`.
    joiner: Option<Person>,
    joined: Option<Device>,
    /// By name, until they have removed something.
    moderators: HashMap<String, (Person, Device)>,
    /// The desktop's own messages that nothing has changed yet, oldest first.
    own: VecDeque<MessageId>,
    /// The hashes of the desktop's messages that were sent in the watch that runs. The client is away for as long as it does.
    sent_away: HashSet<[u8; 8]>,
    /// Of these, the ones deleted in the same watch. No client can know them by id.
    never_seen: HashSet<[u8; 8]>,
    /// The messages of others that earlier waits counted.
    waited: usize,
    #[cfg(feature = "calls")]
    voice: dilla_client::state::ChannelId,
    #[cfg(feature = "calls")]
    calls: crate::call::CallOps,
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

    /// For a real server, which has no `/debug/clock` for the sign-ups to ask.
    #[cfg(feature = "calls")]
    pub fn on_wall_clock(mut self) -> Result<Self, String> {
        self.world["control"] = crate::call::wall_clock().map_err(|_| "E_CLOCK")?.into();
        Ok(self)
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
            #[cfg(feature = "calls")]
            op if crate::call::OPS.contains(&op) => {
                let place = crate::call::Place {
                    desk: &set.desk.client,
                    community: set.community,
                    voice: set.voice.0,
                    phone: set.phone,
                    invite: &set.invite,
                    world: &self.world,
                    dir: &self.dir,
                };
                set.calls.run(op, line, place).await
            }
            "send" if line["other"] == true => {
                let sent = set.other()?.send(n()?).await?;
                set.desk
                    .item(*sent.last().ok_or("E_BAD_LINE")?, |i| i.seq.is_some())
                    .await?;
                Ok(json!({}))
            }
            // One that names everybody.
            "send" if line["mention"] == true => {
                let id = set.desk.say("<@everyone> it is done").await?;
                set.sent(vec![id]);
                Ok(json!({}))
            }
            "send" => {
                let ids = set.desk.send(n()?).await?;
                set.sent(ids);
                Ok(json!({}))
            }
            "wait" => set.wait(n()? as usize).await,
            "edit" | "delete" => {
                let id = match line["which"].as_str() {
                    Some("oldest") => set.own.pop_front(),
                    Some("newest") => set.own.pop_back(),
                    _ => return Err("E_BAD_LINE".to_owned()),
                };
                let id = id.ok_or("E_NOTHING_TO_CHANGE")?;
                set.change(id, op == "edit").await?;
                // With `untold` it is as if the server had deleted it by itself.
                if op == "delete" && line["untold"] != true {
                    set.deleted(id);
                }
                Ok(json!({}))
            }
            "moderator" => {
                let name = line["name"].as_str().ok_or("E_BAD_LINE")?;
                let person = person(&self.world, &self.dir, name).await?;
                set.moderator(name, person).await
            }
            "remove" if line["by"].is_string() => {
                let name = line["by"].as_str().ok_or("E_BAD_LINE")?;
                let root = self.dir.join("peer").join(format!("{name}-2"));
                let new = (line["device"] == "new").then_some(root.as_path());
                set.remove_by(name, new).await
            }
            "remove" => match line["which"].as_str() {
                Some(which @ ("oldest" | "newest")) => {
                    set.remove(&set.desk, which == "oldest").await
                }
                _ => Err("E_BAD_LINE".to_owned()),
            },
            "present" => set.until_presence(true).await,
            "absent" => set.until_presence(false).await,
            "watch" => set.start_watch().await,
            "watched" => {
                let (stop, task, watched) = set.watch.take().ok_or("E_NOT_WATCHING")?;
                let _ = stop.send(());
                task.await.map_err(|_| "E_PANICKED")?;
                let w = watched.lock().map_err(|_| "E_PANICKED")?;
                let gap = w.gap.max(w.answered.elapsed()).as_millis() as u64;
                Ok(
                    json!({ "samples": w.samples, "seen": w.seen, "failed": w.failed, "gap_ms": gap }),
                )
            }
            "sighted" => {
                let (_, _, watched) = set.watch.as_ref().ok_or("E_NOT_WATCHING")?;
                let at = watched.lock().map_err(|_| "E_PANICKED")?.sighted;
                Ok(json!({ "at": at }))
            }
            "add_member" => set.add_member().await,
            "remove_member" => set.remove_member().await,
            "ledger" => Ok(json!({ "entries": ledger::to_json(&set.desk.ledger().await?) })),
            "compare" => {
                let shown = ledger::from_json(&line["shown"]).ok_or("E_BAD_LEDGER")?;
                let sent = set.desk.ledger().await?;
                let v = ledger::compare(&sent, &shown, &set.never_seen);
                Ok(json!({
                    "sent": sent.len(), "missing": v.missing, "gone": v.gone, "doubled": v.doubled, "out_of_order": v.out_of_order,
                    "stale": v.stale, "unknown": v.unknown, "clean": v.clean(),
                }))
            }
            _ => Err("E_BAD_LINE".to_owned()),
        }
    }

    async fn setup(&self) -> Result<Set, String> {
        let text = |v: &Value| v.as_str().map(str::to_owned).ok_or("E_BAD_WORLD");
        let public = text(&self.world["public"])?;
        let mut people = Vec::new();
        for name in ["desktop", "phone", "leaver", "joiner"] {
            people.push(person(&self.world, &self.dir, name).await?);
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
        #[cfg(feature = "calls")]
        let voice = onboarding
            .create_channel(community, NewChannelKind::Voice, "voice", None, &[])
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
        join_server(&phone, &invite).await?.stop();
        let left = Device::open(join_server(&leaver, &invite).await?).await?;
        let set = Set {
            desk,
            community,
            phone: UserId(phone.user_id),
            watch: None,
            edits: 0,
            invite,
            leaver: Some((left, UserId(leaver.user_id))),
            joiner: Some(joiner),
            joined: None,
            moderators: HashMap::new(),
            own: VecDeque::new(),
            sent_away: HashSet::new(),
            never_seen: HashSet::new(),
            waited: 0,
            #[cfg(feature = "calls")]
            voice,
            #[cfg(feature = "calls")]
            calls: crate::call::CallOps::default(),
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

/// The members area of the desktop's client, and its state.
type Members = (
    dilla_client::features::members::Members,
    watch::Receiver<Arc<dilla_client::state::AppState>>,
);

struct Watched {
    samples: u32,
    seen: u32,
    failed: u32,
    /// The longest time between two answers, and when the last one came.
    gap: Duration,
    answered: Instant,
    /// Unix milliseconds of the first answer that showed the phone connected.
    sighted: Option<u64>,
}

impl Watched {
    fn look(&mut self, answer: Result<bool, String>) {
        let Ok(there) = answer else {
            self.failed += 1;
            return;
        };
        self.samples += 1;
        self.seen += u32::from(there);
        self.gap = self.gap.max(self.answered.elapsed());
        self.answered = Instant::now();
        if there && self.sighted.is_none() {
            let now = SystemTime::now().duration_since(UNIX_EPOCH);
            self.sighted = now.ok().map(|d| d.as_millis() as u64);
        }
    }
}

/// How long the server may take to notice a connection made or closed.
const NOTICE: Duration = Duration::from_secs(20);

/// Whether the server lists `phone` as connected, asked now.
async fn seen(desk: &Members, community: CommunityId, phone: UserId) -> Result<bool, String> {
    let client = &desk.1;
    // The answer lands in the state after the call: only a map that was not there before is read.
    let before = client.borrow().people.presence.get(&community).cloned();
    desk.0
        .load_presence(community)
        .await
        .map_err(|e| code(&e.code))?;
    if before.is_none() {
        let mut state = client.clone();
        let there = state.wait_for(|s| s.people.presence.contains_key(&community));
        let _ = tokio::time::timeout(NOTICE, there).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    let state = client.borrow();
    let status = state
        .people
        .presence
        .get(&community)
        .and_then(|p| p.get(&phone));
    Ok(*status.ok_or("E_NO_PRESENCE")? != Presence::Offline)
}

impl Set {
    fn members(&self) -> Members {
        (self.desk.client.members(), self.desk.client.state())
    }

    /// A member who is neither the owner nor the phone.
    fn other(&self) -> Result<&Device, String> {
        let leaver = self.leaver.as_ref().map(|(device, _)| device);
        Ok(self.joined.as_ref().or(leaver).ok_or("E_NOBODY")?)
    }

    async fn until_presence(&self, present: bool) -> Answer {
        let desk = self.members();
        let end = tokio::time::Instant::now() + NOTICE;
        while seen(&desk, self.community, self.phone).await? != present {
            if tokio::time::Instant::now() > end {
                return Err(if present { "E_ABSENT" } else { "E_PRESENT" }.to_owned());
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        Ok(json!({}))
    }

    async fn start_watch(&mut self) -> Answer {
        if self.watch.is_some() {
            return Err("E_WATCHING_ALREADY".to_owned());
        }
        self.until_presence(false).await?;
        self.sent_away.clear();
        let (stop, mut stopped) = oneshot::channel();
        let (desk, community, phone) = (self.members(), self.community, self.phone);
        let watched = Arc::new(Mutex::new(Watched {
            samples: 0,
            seen: 0,
            failed: 0,
            gap: Duration::ZERO,
            answered: Instant::now(),
            sighted: None,
        }));
        let looks = watched.clone();
        let task = tokio::spawn(async move {
            loop {
                let answer = seen(&desk, community, phone).await;
                if let Ok(mut w) = looks.lock() {
                    w.look(answer);
                }
                tokio::select! {
                    _ = &mut stopped => return,
                    () = tokio::time::sleep(Duration::from_secs(1)) => {}
                }
            }
        });
        self.watch = Some((stop, task, watched));
        Ok(json!({}))
    }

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

    fn sent(&mut self, ids: Vec<MessageId>) {
        if self.watch.is_some() {
            let hashes = ids.iter().map(|id| ledger::short_hash(&id.0));
            self.sent_away.extend(hashes);
        }
        self.own.extend(ids);
    }

    fn deleted(&mut self, id: MessageId) {
        let hash = ledger::short_hash(&id.0);
        if self.watch.is_some() && self.sent_away.contains(&hash) {
            self.never_seen.insert(hash);
        }
    }

    /// Edits or deletes its own message `id`, and waits until it shows the change as the server's.
    async fn change(&mut self, id: MessageId, edit: bool) -> Answer {
        let messages = self.desk.client.messages();
        if edit {
            self.edits += 1;
            let text = format!("edited text {}", self.edits);
            called!(messages.edit(self.desk.channel, id, text))?;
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
        Ok(json!({}))
    }

    /// `by` removes somebody else's message with a signed proof, which every device reads from the group's feed of removals.
    async fn remove(&self, by: &Device, oldest: bool) -> Answer {
        by.ledger().await?; // Every page is loaded.
        let (id, seq, body) = {
            let state = by.client.state();
            let state = state.borrow();
            let mut others = by.items(&state).iter().filter_map(|i| {
                let there = !i.own && i.state == TimelineItemState::Ok;
                Some((i.msg_id?, i.seq?, i.body.to_string())).filter(|_| there)
            });
            let found = if oldest { others.next() } else { others.last() };
            found.ok_or("E_NOTHING_TO_REMOVE")?
        };
        let end = tokio::time::Instant::now() + WAIT;
        loop {
            let moderation = by.client.moderation();
            let done = moderation.remove_message(by.channel, id, seq, "test", &body);
            match done.await.map_err(|e| code(&e.code))?.removal {
                Removal::Accepted => break,
                // A device signs none in the first seconds after it was added.
                Removal::Rejected(Refusal::Clock) if tokio::time::Instant::now() < end => {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
                Removal::Rejected(_) => return Err("E_REMOVAL_REJECTED".to_owned()),
                Removal::Unknown => return Err("E_REMOVAL_UNKNOWN".to_owned()),
            }
        }
        self.desk
            .item(id, |i| i.state == TimelineItemState::Deleted)
            .await?;
        Ok(json!({}))
    }

    /// Somebody new joins and gets the right to remove.
    async fn moderator(&mut self, name: &str, person: Person) -> Answer {
        let device = Device::open(join_server(&person, &self.invite).await?).await?;
        let roles = self.desk.client.roles();
        let role = roles
            .create_role(self.community, name, 0, false, false, MANAGE_MESSAGES)
            .await
            .map_err(|e| code(&e.code))?;
        let user = UserId(person.user_id);
        let granted = roles.grant_role(self.community, user, role).await;
        granted.map_err(|e| code(&e.code))?;
        self.moderators.insert(name.to_owned(), (person, device));
        Ok(json!({}))
    }

    /// The moderator removes a new message, on a device made for it when `new` has a folder, and is put out of the server.
    async fn remove_by(&mut self, name: &str, new: Option<&Path>) -> Answer {
        let (mut person, mut device) = self.moderators.remove(name).ok_or("E_NOBODY")?;
        if let Some(root) = new {
            let second = Device::open(second_device(&mut person, root).await?).await?;
            std::mem::replace(&mut device, second).client.stop();
        }
        let read = device.client.roles().load_access(self.community).await;
        read.map_err(|e| code(&e.code))?;
        until(&device.client, |s| {
            let bits = viewer_channel_bits(s, device.channel);
            bits.is_some_and(|b| b & u64::from(MANAGE_MESSAGES) != 0)
        })
        .await?;
        // Not the desktop's: nobody removes what the owner wrote.
        for id in self.other()?.send(1).await? {
            device
                .item(id, |i| i.state == TimelineItemState::Ok)
                .await?;
        }
        self.remove(&device, false).await?;
        self.put_out(device, UserId(person.user_id)).await
    }

    async fn add_member(&mut self) -> Answer {
        let person = self.joiner.take().ok_or("E_JOINED_ALREADY")?;
        let before = self.desk.epoch().await?;
        self.joined = Some(Device::open(join_server(&person, &self.invite).await?).await?);
        self.epoch_moved(before).await
    }

    async fn remove_member(&mut self) -> Answer {
        let (device, user) = self.leaver.take().ok_or("E_REMOVED_ALREADY")?;
        self.put_out(device, user).await
    }

    async fn put_out(&self, device: Device, user: UserId) -> Answer {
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
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        Ok(json!({}))
    }
}

/// A new account on the test host, in a folder of its name.
pub(crate) async fn person(world: &Value, dir: &Path, name: &str) -> Result<Person, String> {
    let text = |v: &Value| v.as_str().map(str::to_owned).ok_or("E_BAD_WORLD");
    let (public, control) = (text(&world["public"])?, text(&world["control"])?);
    // The host's last invite is the one for many accounts (testing/host.rs uses the same).
    let invites = world["invites"].as_array().ok_or("E_BAD_WORLD")?;
    let invite = text(invites.last().ok_or("E_BAD_WORLD")?)?;
    let root = dir.join("peer").join(name);
    Ok(sign_up_at(&public, &control, &root, &invite, name, name).await)
}

fn keys(person: &Person) -> Arc<dyn Keychain> {
    person.kc.clone()
}

/// The person's client, online and in the server of the invite.
pub(crate) async fn join_server(
    person: &Person,
    invite: &str,
) -> Result<dilla_client::Client, String> {
    let client = start(person.cfg.clone(), keys(person)).await?;
    client
        .onboarding()
        .join(invite)
        .await
        .map_err(|e| code(&e.code))?;
    client.refresh();
    Ok(client)
}
