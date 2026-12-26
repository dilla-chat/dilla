//! `m0-peer seed-host`: a store like spike (a)'s (`m0-seed`), on a real test host, so that a phone can go on with it. Every
//! person is an account of the host's, every message was sent by a running client and taken in by the phone's.
//!
//! The phone is an account whose first device is this program's until it is done. Then its store goes to `--out` with a header
//! iOS can read, beside its key and the name of the key as the Swift client keeps them: `store.db`, `store.db.id`,
//! `store-<name>.key`, and `phone.json`. This program's copy is never opened again.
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

use crate::device::{called, instance, start, until};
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
        big: 60,
        channel: 30,
        dm: 12,
    };

    fn groups(&self) -> usize {
        1 + self.channels + self.dms
    }

    fn messages(&self) -> usize {
        self.big + self.channels * self.channel + self.dms * self.dm
    }
}

/// The desktop, who owns the server, and two more write in the channels.
const WRITERS: usize = 3;
/// People signed up or joining at once.
const AT_ONCE: usize = 6;
/// How long a step may stand still.
const STILL: Duration = Duration::from_secs(60);
/// Messages one writer has waiting in one group, at most.
const WAITING: usize = 40;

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
    let end = Instant::now() + STILL;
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

/// Opens a channel that a client may not have heard of yet, and waits until it is in its group.
async fn open(client: &Client, channel: ChannelId) -> Result<GroupRow, String> {
    until(client, |s| s.channels.iter().any(|c| c.id == channel)).await?;
    called!(client.open_channel(channel))?;
    joined(client, channel).await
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
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

/// Exit: 0 done, 1 a code on stderr, 2 usage.
pub async fn main(args: &[&str]) -> std::process::ExitCode {
    let (world, out, plan) = match args {
        ["--world", world, "--out", out] => (world, out, Plan::FULL),
        ["--world", world, "--out", out, "--small"] => (world, out, Plan::SMALL),
        _ => {
            eprintln!("usage: m0-peer seed-host --world <file> --out <dir> [--small]");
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

    // Everybody is there once. They leave key packages behind, by which others can add them later.
    let there = Arrivals {
        server: public.clone(),
        desk: desk.clone(),
        community,
        big,
    };
    let phone_client = Arc::new(there.take(phone).await?);
    let mut writers = vec![desk.clone()];
    for person in &people[2..=WRITERS] {
        writers.push(Arc::new(there.take(person).await?));
    }
    let there = Arc::new(there);
    let mut tasks = JoinSet::new();
    for person in people[WRITERS + 1..].iter().cloned() {
        let (there, limit) = (there.clone(), limit.clone());
        tasks.spawn(async move {
            let _turn = limit.acquire_owned().await.map_err(|_| "E_OTHER")?;
            there.take(&person).await?.stop();
            Ok(())
        });
    }
    all(tasks).await?;
    say("everybody is in the big channel", began);

    let mut channels = vec![(big, plan.big)];
    // Who else is in which of the others, by their place in `people`.
    let mut theirs: Vec<Vec<ChannelId>> = vec![Vec::new(); people.len()];
    for n in 0..plan.channels {
        // The phone, the writers, and a share of the others.
        let few = plan.channel_members - WRITERS - 1;
        let some = (0..few).map(|i| WRITERS + 1 + (n * few + i) % (people.len() - WRITERS - 1));
        let some: Vec<usize> = some.collect();
        let members = (0..=WRITERS)
            .chain(some.iter().copied())
            .map(|p| people[p].user);
        let access = PrivateAccess {
            roles: Vec::new(),
            members: members.filter(|u| *u != desktop.user).collect(),
        };
        let name = format!("c{n:02}");
        let made = onboarding
            .create_channel_with(
                community,
                NewChannelKind::Text,
                &name,
                None,
                &[],
                Some(&access),
            )
            .await
            .map_err(|e| code(&e.code))?;
        called!(desk.open_channel(made))?;
        channels.push((made, plan.channel));
        some.iter().for_each(|p| theirs[*p].push(made));
    }
    say("the channels are there", began);
    // Nobody is in a channel's group before they opened it.
    for client in writers[1..].iter().chain([&phone_client]) {
        for (channel, _) in &channels[1..] {
            open(client, *channel).await?;
        }
    }
    let mut tasks = JoinSet::new();
    for (person, theirs) in people.iter().cloned().zip(theirs) {
        let (server, limit) = (public.clone(), limit.clone());
        if theirs.is_empty() {
            continue;
        }
        tasks.spawn(async move {
            let _turn = limit.acquire_owned().await.map_err(|_| "E_OTHER")?;
            let client = person.start(&server).await?;
            for channel in theirs {
                open(&client, channel).await?;
            }
            client.stop();
            Ok(())
        });
    }
    all(tasks).await?;
    for (channel, _) in &channels {
        settled(&desk, *channel).await?;
    }
    say(&format!("{} channels", channels.len()), began);

    let mut tasks = JoinSet::new();
    let mut busy = Vec::new();
    for _ in &writers {
        busy.push(Arc::new(tokio::sync::Semaphore::new(6)));
    }
    for (channel, count) in &channels {
        for (w, writer) in writers.iter().enumerate() {
            let share = count / WRITERS + usize::from(w < count % WRITERS);
            let (writer, busy, channel) = (writer.clone(), busy[w].clone(), *channel);
            tasks.spawn(async move {
                let _turn = busy.acquire_owned().await.map_err(|_| "E_OTHER")?;
                let group = joined(&writer, channel).await?.group_id;
                for n in 0..share {
                    called!(writer.send_text(channel, words(n)))?;
                    if n % WAITING == WAITING - 1 {
                        until_sent(&writer, group, WAITING / 2).await?;
                    }
                }
                until_sent(&writer, group, 0).await
            });
        }
    }
    // Each direct message is written by the other person: they are the last ones, one after another.
    let friends: Vec<Someone> = people[people.len() - plan.dms..].to_vec();
    for friend in friends.iter().cloned() {
        let (limit, server, me, count) = (limit.clone(), public.clone(), phone.user, plan.dm);
        let phone_client = phone_client.clone();
        tasks.spawn(async move {
            let _turn = limit.acquire_owned().await.map_err(|_| "E_OTHER")?;
            let client = friend.start(&server).await?;
            let channel = called!(client.dms().open_dm(me))?;
            called!(client.dms().open(channel))?;
            let group = joined(&client, channel).await?.group_id;
            joined(&phone_client, channel).await?;
            settled(&client, channel).await?;
            for n in 0..count {
                called!(client.dms().send_text(channel, words(n)))?;
                if n % WAITING == WAITING - 1 {
                    until_sent(&client, group, WAITING / 2).await?;
                }
            }
            until_sent(&client, group, 0).await?;
            client.stop();
            Ok(())
        });
    }
    all(tasks).await?;
    say(&format!("{} messages are sent", plan.messages()), began);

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
    stop(phone_client).await?;
    drop((there, desk));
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
    // The last file: with it the seeding is whole.
    let left = json!({
        "phone": phone.user.0, "desktop": desktop.to_json(), "friend": friends[0].to_json(), "community": community.0, "big": big.0,
        "members": people[WRITERS + 1..].iter().map(|p| p.user.0).collect::<Vec<_>>(),
    });
    write_private(&dir.join("people.json"), left.to_string().as_bytes()).map_err(|_| "E_FILE")?;
    Ok(())
}

/// Where people arrive.
struct Arrivals {
    server: String,
    desk: Arc<Client>,
    community: CommunityId,
    big: ChannelId,
}

impl Arrivals {
    /// Starts `person`'s client, lets them join the server, and answers when they are in the big channel's group.
    async fn take(&self, person: &Someone) -> Result<Client, String> {
        let client = person.start(&self.server).await?;
        // An invite of the app's works ten times.
        let invite = self
            .desk
            .onboarding()
            .create_invite(self.community)
            .await
            .map_err(|e| code(&e.code))?;
        client
            .onboarding()
            .join(&invite.code)
            .await
            .map_err(|e| code(&e.code))?;
        client.refresh();
        open(&client, self.big).await?;
        Ok(client)
    }
}

/// Waits until nobody waits to be added or removed: the group's epoch stands still and no proposal is left.
async fn settled(client: &Client, channel: ChannelId) -> Result<(), String> {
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

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut bytes = [0; N];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|_| "E_FILE")?;
    Ok(bytes)
}

fn hex(bytes: &[u8]) -> String {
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
