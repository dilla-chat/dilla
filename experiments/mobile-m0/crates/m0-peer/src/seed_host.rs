//! `m0-peer seed-host`: a store like spike (a)'s (`m0-seed`), on a real test host, so that a phone can go on with it. Every
//! person is an account of the host's, every message was sent by a running client and taken in by the phone's.
//!
//! The phone is an account whose first device is this program's until it is done. Then its store goes to `--out` with a header
//! iOS can read, beside its key and the name of the key as the Swift client keeps them: `store.db`, `store.db.id`,
//! `store-<name>.key`, and `phone.json`. This program's copy stays in `people/p000`, as the desktop's client keeps it, with its keys in
//! `phone-keys.txt` beside `people/`: for a phone that runs that client (the iPhone test). Both copies are one device, so only one
//! of them may ever be opened again.
//!
//! What `rounds` needs stays beside the world file, in `people/` and `people.json`. Keys lie there in files of mode 0600, for
//! throwaway accounts only.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dilla_client::Client;
use dilla_client::features::signup::{NewChannelKind, PrivateAccess};
use dilla_client::keychain::MemoryKeychain;
use dilla_client::seams::InstanceConfig;
use dilla_client::state::{ChannelId, CommunityId, UserId};
use dilla_client::store::{DB_FILE, store_keychain_account};
use dilla_client::sync::GroupRow;
use dilla_client::sync::api::try_core;
use dilla_client::testing::host::{Person, sign_up_at};
use dilla_core::mls::{ConnHandle, DillaGroup, DillaProvider};
use m0_core_ffi::{HeaderMode, LockMode, M0Core, convert_store, open_connection};
use openmls::prelude::GroupId;
use serde_json::{Value, json};
use tokio::task::JoinSet;

use crate::device::{called, instance, online, start, until};
use crate::phone::{keys_from, keys_to_json};
use crate::{code, read_json, write_private};

/// How many of everything. The groups are the big channel, the other channels and the direct messages.
#[derive(Clone, Copy)]
pub struct Plan {
    pub channels: usize,
    pub dms: usize,
    pub big_members: usize,
    pub channel_members: usize,
    pub big: usize,
    pub channel: usize,
    pub dm: usize,
}

impl Plan {
    pub const FULL: Self = Self {
        channels: 29,
        dms: 20,
        big_members: 200,
        channel_members: 20,
        big: 10_000,
        channel: 2_800,
        dm: 440,
    };
    /// To try the program with.
    pub const SMALL: Self = Self {
        channels: 2,
        dms: 2,
        big_members: 12,
        channel_members: 6,
        big: 900,
        channel: 300,
        dm: 12,
    };

    /// The iPhone test's (`phone-client-probe/iphone-test.md`): FULL's people, with few messages.
    pub const PHONE: Self = Self {
        big: 500,
        channel: 60,
        dm: 60,
        ..Self::FULL
    };

    fn groups(&self) -> usize {
        1 + self.channels + self.dms
    }

    fn messages(&self) -> usize {
        self.big + self.channels * self.channel + self.dms * self.dm
    }
}

const VIEW_CHANNEL: u32 = 1;
/// The desktop, who owns the server, and two more write in the channels.
const WRITERS: usize = 3;
/// People signed up or joining at once.
const AT_ONCE: usize = 6;
/// How long a step may stand still.
const STILL: Duration = Duration::from_secs(300);
/// How often somebody tries to get into a channel.
const TRIES: u64 = 30;
/// Channels one writer writes in at once, and the messages handed over at once in each.
const WRITING: usize = 10;
const LOT: usize = 20;

/// Someone whose client can be started again.
#[derive(Clone)]
pub struct Someone {
    root: PathBuf,
    pub user: UserId,
    keys: Arc<MemoryKeychain>,
}

impl Someone {
    fn of(person: &Person, root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            user: UserId(person.user_id),
            keys: person.kc.clone(),
        }
    }

    fn to_json(&self) -> Value {
        json!({ "root": self.root.file_name().and_then(|n| n.to_str()), "user": self.user.0, "keys": keys_to_json(&self.keys) })
    }

    pub fn read(people: &Path, value: &Value) -> Result<Self, String> {
        Ok(Self {
            root: people.join(value["root"].as_str().ok_or("E_FILE")?),
            user: UserId(serde_json::from_value(value["user"].clone()).map_err(|_| "E_FILE")?),
            keys: Arc::new(keys_from(&value["keys"])?),
        })
    }

    fn instance(&self, server: &str) -> Result<InstanceConfig, String> {
        instance(&self.root, server)
    }

    pub async fn start(&self, server: &str) -> Result<Client, String> {
        start(self.instance(server)?, self.keys.clone()).await
    }
}

/// The groups a client's core holds.
pub async fn groups(client: &Client) -> Result<Vec<GroupRow>, String> {
    let raw = try_core(&client.core_handle(), |c| c.groups())
        .await
        .map_err(|_| "E_CORE_POISONED")?
        .map_err(|e| code(e.code))?;
    Ok(GroupRow::decode_all(&raw).map_err(|_| "E_DECODE")?)
}

/// A client's group of `channel` once it is in it.
pub async fn joined(client: &Client, channel: ChannelId) -> Result<GroupRow, String> {
    joined_within(client, channel, STILL).await
}

async fn joined_within(
    client: &Client,
    channel: ChannelId,
    limit: Duration,
) -> Result<GroupRow, String> {
    let end = Instant::now() + limit;
    while Instant::now() < end {
        let all = groups(client).await?;
        if let Some(row) = all
            .into_iter()
            .find(|g| g.target_id == channel.0 && g.state == 2)
        {
            return Ok(row);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let all = groups(client).await?;
    let state = all
        .iter()
        .find(|g| g.target_id == channel.0)
        .map(|g| g.state);
    eprintln!("not joined: state {state:?}, {} groups", all.len());
    Err("E_NOT_JOINED".to_owned())
}

/// Opens a channel that a client may not have heard of yet, and waits until it is in its group. Several people who join at once are
/// in each other's way, and the ones who lose try again, as somebody who opens the channel once more does.
pub async fn open(client: &Client, channel: ChannelId) -> Result<GroupRow, String> {
    until(client, |s| s.channels.iter().any(|c| c.id == channel)).await?;
    let mut last: Result<(), String> = Err("E_NOT_JOINED".to_owned());
    for wait in 1..=TRIES {
        last = called!(client.open_channel(channel)).map(|_| ());
        // Sometimes the client is in the group for a moment and then needs to join again, which it did not do by itself in five minutes.
        if last.is_ok() {
            match joined_within(client, channel, Duration::from_secs(20)).await {
                Ok(row) => return Ok(row),
                Err(code) => last = Err(code),
            }
        }
        let ms = wait * 100 + u64::from(random::<1>()?[0]) * 2;
        tokio::time::sleep(Duration::from_millis(ms)).await;
    }
    Err(last.err().unwrap_or_else(|| "E_NOT_JOINED".to_owned()))
}

/// How many messages of a client's wait in `group`.
async fn waiting(client: &Client, group: [u8; 16]) -> Result<usize, String> {
    let raw = try_core(&client.core_handle(), move |c| c.outbox(&group))
        .await
        .map_err(|_| "E_CORE_POISONED")?
        .map_err(|e| code(e.code))?;
    let rows = dilla_client::gateway::frames::Value::decode(&raw).map_err(|_| "E_DECODE")?;
    Ok(rows.as_array().ok_or("E_DECODE")?.len())
}

/// Waits until at most `most` of them wait. Fails when their number stands still.
pub async fn until_sent(client: &Client, group: [u8; 16], most: usize) -> Result<(), String> {
    let (mut least, mut end) = (usize::MAX, Instant::now() + STILL);
    loop {
        let now = waiting(client, group).await?;
        if now <= most {
            return Ok(());
        }
        if now < least {
            (least, end) = (now, Instant::now() + STILL);
        }
        if Instant::now() > end {
            return Err("E_NOT_SENT".to_owned());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Waits until a client has all of a channel's messages below `end`, its own among them. A send is answered only when the screen shows
/// it, and here there is none, so this is how one knows that everything went out.
async fn until_seq(client: &Client, channel: ChannelId, end: u64) -> Result<(), String> {
    let (mut most, mut late) = (0, Instant::now() + STILL);
    loop {
        let now = joined(client, channel).await?.next_seq;
        if now >= end {
            return Ok(());
        }
        if now > most {
            (most, late) = (now, Instant::now() + STILL);
        }
        if Instant::now() > late {
            return Err("E_NOT_SENT".to_owned());
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Exit: 0 done, 1 a code on stderr, 2 usage.
pub async fn main(args: &[&str]) -> std::process::ExitCode {
    let (world, out, plan) = match args {
        ["--world", world, "--out", out] => (world, out, Plan::FULL),
        ["--world", world, "--out", out, "--small"] => (world, out, Plan::SMALL),
        ["--world", world, "--out", out, "--phone"] => (world, out, Plan::PHONE),
        _ => {
            eprintln!("usage: m0-peer seed-host --world <file> --out <dir> [--small | --phone]");
            return std::process::ExitCode::from(2);
        }
    };
    match seed(Path::new(world), Path::new(out), plan).await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(code) => {
            eprintln!("{code}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn say(what: &str, since: Instant) {
    eprintln!("{:>6} s  {what}", since.elapsed().as_secs());
}

/// Every task's answer, or the first failure.
async fn all<T: 'static>(mut tasks: JoinSet<Result<T, String>>) -> Result<Vec<T>, String> {
    let mut done = Vec::new();
    while let Some(one) = tasks.join_next().await {
        done.push(one.map_err(|_| "E_PANICKED")??);
    }
    Ok(done)
}

pub async fn seed(world: &Path, out: &Path, plan: Plan) -> Result<(), String> {
    let began = Instant::now();
    let dir = world.parent().ok_or("E_FILE")?.to_path_buf();
    let people_dir = dir.join("people");
    if people_dir.exists() || out.join(DB_FILE).exists() {
        return Err("E_SEEDED_ALREADY".to_owned());
    }
    std::fs::create_dir_all(out).map_err(|_| "E_FILE")?;
    let world = read_json(world)?;
    let text = |v: &Value| v.as_str().map(str::to_owned).ok_or("E_BAD_WORLD");
    let (public, control) = (text(&world["public"])?, text(&world["control"])?);
    let invite = text(
        world["invites"]
            .as_array()
            .and_then(|i| i.last())
            .ok_or("E_BAD_WORLD")?,
    )?;

    // The phone, the writers, and the rest. The last ones have the direct messages.
    let limit = Arc::new(tokio::sync::Semaphore::new(AT_ONCE));
    let mut tasks = JoinSet::new();
    for n in 0..plan.big_members {
        let (public, control, invite) = (public.clone(), control.clone(), invite.clone());
        let (root, limit) = (people_dir.join(format!("p{n:03}")), limit.clone());
        tasks.spawn(async move {
            let _turn = limit.acquire_owned().await.map_err(|_| "E_OTHER")?;
            let name = format!("p{n:03}");
            let person = sign_up_at(&public, &control, &root, &invite, &name, &name).await;
            Ok((n, Someone::of(&person, &root)))
        });
    }
    let mut people = all(tasks).await?;
    people.sort_by_key(|(n, _)| *n);
    let people: Vec<Someone> = people.into_iter().map(|(_, p)| p).collect();
    say(&format!("{} accounts", people.len()), began);

    let (phone, desktop) = (&people[0], &people[1]);
    let desk = Arc::new(desktop.start(&public).await?);
    let onboarding = desk.onboarding();
    let community = onboarding
        .create_server("test")
        .await
        .map_err(|e| code(&e.code))?;
    desk.refresh();
    until(&desk, |s| s.communities.iter().any(|c| c.id == community)).await?;
    let big = onboarding
        .create_channel(community, NewChannelKind::Text, "big", None, &[])
        .await
        .map_err(|e| code(&e.code))?;
    called!(desk.open_channel(big))?;
    joined(&desk, big).await?;

    let mut there = Arrivals {
        server: public.clone(),
        desk: desk.clone(),
        community,
        channels: vec![big],
    };
    let mut phone_client = Arc::new(there.come(phone).await?);
    there.enter(&phone_client, phone, &[big]).await?;
    let mut writers = vec![desk.clone()];
    for person in &people[2..=WRITERS] {
        let client = Arc::new(there.come(person).await?);
        there.enter(&client, person, &[big]).await?;
        writers.push(client);
    }
    let access = PrivateAccess {
        roles: Vec::new(),
        members: [0]
            .into_iter()
            .chain(2..=WRITERS)
            .map(|p| people[p].user)
            .collect(),
    };
    for n in 0..plan.channels {
        let made = onboarding
            .create_channel_with(
                community,
                NewChannelKind::Text,
                &format!("c{n:02}"),
                None,
                &[],
                Some(&access),
            )
            .await
            .map_err(|e| code(&e.code))?;
        called!(desk.open_channel(made))?;
        // Nobody is in a channel's group before they opened it.
        for client in writers[1..].iter().chain([&phone_client]) {
            open(client, made).await?;
        }
        there.channels.push(made);
    }
    say(&format!("{} channels", 1 + plan.channels), began);

    // Each channel took one of the 32 key packages by which others add the phone, and a client makes new ones only when it connects.
    // The direct messages need one each.
    stop(phone_client).await?;
    phone_client = Arc::new(phone.start(&public).await?);
    online(&phone_client).await?;
    let quiet = phone_client.hold_publisher();

    // Each of the others comes once and leaves again: started a second time, a client first reads the lists of everybody who came after
    // it. Before they enter the big channel they enter their share of the small ones, and the last ones write to the phone.
    let there = Arc::new(there);
    let few = plan.channel_members - WRITERS - 1;
    let others = &people[WRITERS + 1..];
    let mut tasks = JoinSet::new();
    for (i, person) in others.iter().cloned().enumerate() {
        let mut theirs: Vec<ChannelId> = Vec::new();
        for n in 0..plan.channels {
            if (0..few).any(|k| (n * few + k) % others.len() == i) {
                theirs.push(there.channels[1 + n]);
            }
        }
        theirs.push(big);
        let writes = i + plan.dms >= others.len();
        let (there, limit, phone_client) = (there.clone(), limit.clone(), phone_client.clone());
        let (me, count) = (phone.user, plan.dm);
        tasks.spawn(async move {
            let _turn = limit.acquire_owned().await.map_err(|_| "E_OTHER")?;
            let client = there.come(&person).await?;
            if writes {
                write_to(&client, me, &phone_client, count).await?;
            }
            there.enter(&client, &person, &theirs).await?;
            client.stop();
            Ok(())
        });
    }
    all(tasks).await?;
    for channel in &there.channels {
        settled(&desk, *channel).await?;
    }
    say("everybody was there", began);

    let channels = there.channels.clone();
    // It takes them in faster in pages, afterwards.
    drop(quiet);
    stop(phone_client).await?;
    // For each message in any channel a client reads a page of the timeline for the screen, 0.3 s of work. Nobody looks at these.
    let quiet = writers
        .iter()
        .map(|w| w.hold_publisher())
        .collect::<Vec<_>>();

    let mut tasks = JoinSet::new();
    let busy: Vec<_> = writers
        .iter()
        .map(|_| Arc::new(tokio::sync::Semaphore::new(WRITING)))
        .collect();
    let mut ends = Vec::new();
    for channel in channels {
        let count = if channel == big {
            plan.big
        } else {
            plan.channel
        };
        let group = joined(&writers[0], channel).await?;
        ends.push((channel, group.next_seq + count as u64));
        for (w, writer) in writers.iter().enumerate() {
            let share = count / WRITERS + usize::from(w < count % WRITERS);
            let (writer, busy) = (writer.clone(), busy[w].clone());
            tasks.spawn(async move {
                let _turn = busy.acquire_owned().await.map_err(|_| "E_OTHER")?;
                for n in 0..share {
                    drop(writer.send_text(channel, words(n)));
                    if n % LOT == LOT - 1 {
                        until_sent(&writer, group.group_id, LOT / 4).await?;
                    }
                }
                Ok(())
            });
        }
    }
    all(tasks).await?;
    for (channel, end) in ends {
        for writer in &writers {
            until_seq(writer, channel, end).await?;
        }
    }
    say(&format!("{} messages are sent", plan.messages()), began);

    let phone_client = Arc::new(phone.start(&public).await?);
    online(&phone_client).await?;
    let quiet_phone = phone_client.hold_publisher();
    let cfg = phone.instance(&public)?;
    let from = cfg.data_dir.join(DB_FILE);
    let from = from.to_str().ok_or("E_FILE")?.to_owned();
    let account = store_keychain_account(&cfg).map_err(|_| "E_STORE")?;
    let key = secret(&phone.keys, &account)?;
    {
        let look = open_connection(&from, &key, None, HeaderMode::Encrypted).map_err(refused)?;
        let (mut most, mut end) = (0, Instant::now() + STILL);
        while shown(&look)? < plan.messages() {
            let now = shown(&look)?;
            if now > most {
                (most, end) = (now, Instant::now() + STILL);
            }
            if Instant::now() > end {
                say(&format!("the phone stands still at {most}"), began);
                return Err("E_PHONE_STILL".to_owned());
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
    drop(quiet_phone);
    stop(phone_client).await?;
    drop((there, desk, quiet));
    for writer in writers {
        stop(writer).await?;
    }
    say("the phone has them all", began);

    let to = out.join(DB_FILE);
    let to = to.to_str().ok_or("E_FILE")?.to_owned();
    let (secret, name): ([u8; 48], [u8; 16]) = (random()?, random()?);
    let (key_to, salt) = secret.split_at(32);
    convert_store(
        from,
        key.to_vec(),
        to.clone(),
        key_to.to_vec(),
        salt.to_vec(),
    )
    .map_err(refused)?;
    let written = write_private(&out.join("store.db.id"), &name)
        .and_then(|()| write_private(&out.join(format!("store-{}.key", hex(&name))), &secret));
    written.map_err(|_| "E_FILE")?;

    let shape = shape(&to, &secret)?;
    let wanted = json!({
        "groups": plan.groups(), "messages": plan.messages(), "big_messages": plan.big, "big_members": plan.big_members,
        "server_channels": 1 + plan.channels, "dms": plan.dms, "median_members": if plan.channels > plan.dms { plan.channel_members } else { 0 },
    });
    println!(
        "{}",
        json!({ "shape": shape, "seconds": began.elapsed().as_secs() })
    );
    for (count, wanted) in wanted.as_object().ok_or("E_OTHER")? {
        if shape[count] != *wanted && *wanted != json!(0) {
            eprintln!("{count}: {}, wanted {wanted}", shape[count]);
            return Err("E_SHAPE".to_owned());
        }
    }
    let info = json!({ "server": public, "user": hex(&phone.user.0), "shape": shape });
    write_private(&out.join("phone.json"), info.to_string().as_bytes()).map_err(|_| "E_FILE")?;
    save_keys(&dir.join("phone-keys.txt"), &phone.keys)?;
    let friend = people.last().ok_or("E_OTHER")?;
    // The last file: with it the seeding is whole.
    let left = json!({
        "phone": phone.user.0, "desktop": desktop.to_json(), "friend": friend.to_json(), "community": community.0, "big": big.0,
        "members": people[WRITERS + 1..].iter().map(|p| p.user.0).collect::<Vec<_>>(),
    });
    write_private(&dir.join("people.json"), left.to_string().as_bytes()).map_err(|_| "E_FILE")?;
    Ok(())
}

/// Keeps a throwaway account's keys, a line `<name> <hex>` each: `probe-seed`'s form, which `probe-ledger` reads.
pub fn save_keys(file: &Path, keys: &MemoryKeychain) -> Result<(), String> {
    use dilla_client::seams::Keychain as _;
    let mut lines = String::new();
    for name in keys.accounts() {
        let key = keys.get(&name).map_err(|_| "E_NO_KEY")?.ok_or("E_NO_KEY")?;
        lines += &format!("{name} {}\n", hex(&key));
    }
    Ok(write_private(file, lines.as_bytes()).map_err(|_| "E_FILE")?)
}

/// Where people arrive.
struct Arrivals {
    server: String,
    desk: Arc<Client>,
    community: CommunityId,
    /// The big one first. Everybody may see that one.
    channels: Vec<ChannelId>,
}

impl Arrivals {
    /// Starts `person`'s client and lets them join the server.
    async fn come(&self, person: &Someone) -> Result<Client, String> {
        let client = person.start(&self.server).await?;
        // An invite of the app's works ten times.
        let onboarding = self.desk.onboarding();
        let invite = onboarding.create_invite(self.community).await;
        let invite = invite.map_err(|e| code(&e.code))?;
        let joined = client.onboarding().join(&invite.code).await;
        joined.map_err(|e| code(&e.code))?;
        client.refresh();
        Ok(client)
    }

    /// Lets them see `channels`, and answers when they are in the groups of all of them.
    async fn enter(
        &self,
        client: &Client,
        person: &Someone,
        channels: &[ChannelId],
    ) -> Result<(), String> {
        for channel in channels {
            if *channel != self.channels[0] {
                see(&self.desk, self.community, *channel, person.user, true).await?;
            }
            open(client, *channel).await?;
        }
        Ok(())
    }
}

/// Lets a person see a private channel, or no longer. Either changes the members of its group.
async fn see(
    desk: &Client,
    server: CommunityId,
    channel: ChannelId,
    who: UserId,
    may: bool,
) -> Result<(), String> {
    const MEMBER: u8 = 1;
    let allow = if may { VIEW_CHANNEL } else { 0 };
    let admin = desk.server_admin();
    let done = admin
        .set_overwrite(server, channel, MEMBER, who.0, allow, 0)
        .wait();
    done.await.map_err(|e| code(&e.code))
}

/// One person's direct messages to the phone.
async fn write_to(
    client: &Client,
    phone: UserId,
    phone_client: &Client,
    count: usize,
) -> Result<(), String> {
    let channel = called!(client.dms().open_dm(phone))?;
    called!(client.dms().open(channel))?;
    let group = joined(client, channel).await?.group_id;
    joined(phone_client, channel).await?;
    settled(client, channel).await?;
    let end = joined(client, channel).await?.next_seq + count as u64;
    let _quiet = client.hold_publisher();
    for n in 0..count {
        drop(client.dms().send_text(channel, words(n)));
        if n % LOT == LOT - 1 {
            until_sent(client, group, LOT / 4).await?;
        }
    }
    until_seq(client, channel, end).await
}

/// Waits until nobody waits to be added or removed: the group's epoch stands still and no proposal is left.
pub async fn settled(client: &Client, channel: ChannelId) -> Result<(), String> {
    let (mut last, mut since) = (0, Instant::now());
    let end = Instant::now() + STILL;
    while Instant::now() < end {
        let row = joined(client, channel).await?;
        if row.epoch != last || row.proposals_pending > 0 || row.pending_commit {
            (last, since) = (row.epoch, Instant::now());
        }
        if since.elapsed() > Duration::from_secs(3) {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    Err("E_NOT_SETTLED".to_owned())
}

/// Stops a client nobody else has. Something of it may keep the store open for longer (a probe said so for a minute), and writes
/// nothing any more: a copy is taken of what is committed, and counted.
async fn stop(client: Arc<Client>) -> Result<(), String> {
    let client = Arc::into_inner(client).ok_or("E_OTHER")?;
    let store = client.store_probe();
    client.stop();
    let end = Instant::now() + Duration::from_secs(5);
    while !store.is_closed() && Instant::now() < end {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(())
}

/// 20 to 400 characters, different for each `n` near another.
fn words(n: usize) -> String {
    let line = "the server is back after lunch and i think we should move it to friday, when everybody has read the notes; ";
    let length = 20 + (n * 7919) % 381;
    let text = format!("{n}: {}", line.repeat(4));
    text[..length].to_owned()
}

fn refused(e: m0_core_ffi::M0Error) -> String {
    let m0_core_ffi::M0Error::Core { code: raw } = e;
    code(&raw)
}

fn secret<const N: usize>(keys: &MemoryKeychain, account: &str) -> Result<[u8; N], String> {
    use dilla_client::seams::Keychain as _;
    let found = keys
        .get(account)
        .map_err(|_| "E_NO_KEY")?
        .ok_or("E_NO_KEY")?;
    Ok(found.as_slice().try_into().map_err(|_| "E_NO_KEY")?)
}

pub fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut bytes = [0; N];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|_| "E_FILE")?;
    Ok(bytes)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The messages a phone can show.
fn shown(conn: &ConnHandle) -> Result<usize, String> {
    let conn = conn.lock().map_err(|_| "E_OTHER")?;
    let count = conn.query_row(
        "SELECT COUNT(*) FROM app_messages WHERE type = 0 AND status = 0",
        [],
        |r| r.get::<_, i64>(0),
    );
    Ok(count.map_err(|_| "E_STORE_SQL")? as usize)
}

/// What the phone's store holds, counted as `m0-seed` counts its own.
fn shape(path: &str, secret: &[u8; 48]) -> Result<Value, String> {
    let (key, salt) = secret.split_at(32);
    let core = M0Core::open(
        path.to_owned(),
        key.to_vec(),
        Some(salt.to_vec()),
        HeaderMode::Readable,
        LockMode::Held,
    )
    .map_err(refused)?;
    let key: [u8; 32] = key.try_into().map_err(|_| "E_OTHER")?;
    let salt: [u8; 16] = salt.try_into().map_err(|_| "E_OTHER")?;
    let conn = open_connection(path, &key, Some(&salt), HeaderMode::Readable).map_err(refused)?;
    let provider = DillaProvider::new(Arc::clone(&conn));
    let mut found: Vec<(usize, usize)> = Vec::new();
    let (mut of_server, mut inactive) = (0, 0);
    // Kind 0 are channels and direct messages; a server's sounds and pictures have a group of their own.
    for row in core
        .groups()
        .map_err(refused)?
        .iter()
        .filter(|g| g.kind == 0)
    {
        of_server += usize::from(row.community_id.is_some());
        inactive += usize::from(row.state != 2);
        let group = DillaGroup::load(&provider, &GroupId::from_slice(&row.group_id))
            .map_err(|_| "E_CORE")?;
        let messages = {
            let conn = conn.lock().map_err(|_| "E_OTHER")?;
            conn.query_row(
                "SELECT COUNT(*) FROM app_messages WHERE type = 0 AND status = 0 AND group_id = ?1",
                [&row.group_id],
                |r| r.get::<_, i64>(0),
            )
            .map_err(|_| "E_STORE_SQL")?
        };
        found.push((group.map_or(0, |g| g.member_count()), messages as usize));
    }
    drop(provider);
    drop(conn);
    core.shut().map_err(refused)?;
    found.sort_unstable();
    let (big_members, big_messages) = *found.last().ok_or("E_NO_GROUP")?;
    Ok(json!({
        "groups": found.len(), "inactive": inactive, "messages": found.iter().map(|f| f.1).sum::<usize>(), "big_messages": big_messages,
        "big_members": big_members, "server_channels": of_server, "dms": found.len() - of_server,
        "median_members": found[found.len() / 2].0,
    }))
}
