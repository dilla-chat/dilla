//! One running copy of the desktop's client library, and the one channel of the check on it.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use dilla_client::Client;
use dilla_client::gateway::frames::Value;
use dilla_client::instances::Instances;
use dilla_client::keychain::MemoryKeychain;
use dilla_client::seams::{InstanceConfig, Keychain};
use dilla_client::signin::{Owed, SignIn, SignInError};
use dilla_client::state::{
    AccountPhase, AppState, ChannelId, ConnectionStatus, MessageId, TimelineItem, TimelineItemState,
};
use dilla_client::store::open_store;
use dilla_client::sync::GroupRow;
use dilla_client::sync::api::try_core;
use dilla_client::testing::host::{PASSWORD, Person, totp_code};

use crate::code;
use crate::ledger::{Entry, entry};

/// How long an operation waits for the state it needs.
pub const WAIT: Duration = Duration::from_secs(60);
/// Pages [`Device::ledger`] reads at most, of 100 rows each.
const PAGES: usize = 200;

/// The answer of one of the client's calls, which come through a channel.
macro_rules! called {
    ($call:expr) => {
        $call
            .await
            .map_err(|_| "E_STOPPED".to_owned())?
            .map_err(|e| crate::code(e.code()))
    };
}
pub(crate) use called;

pub struct Device {
    pub client: Client,
    pub channel: ChannelId,
}

/// The instance `server` under the data folder `root`: the one it has, or a new one.
pub fn instance(root: &Path, server: &str) -> Result<InstanceConfig, String> {
    let mut all = Instances::load(root).map_err(|_| "E_STORE")?;
    let server = server.parse().map_err(|_| "E_ADDRESS")?;
    match all.find(&server) {
        Some(found) => Ok(found.clone()),
        None => Ok(all.add(server).map_err(|_| "E_STORE")?),
    }
}

/// Starts the client and waits until it is online. `Client::start` blocks, so it runs off the async workers.
pub async fn start(cfg: InstanceConfig, kc: Arc<dyn Keychain>) -> Result<Client, String> {
    let client = tokio::task::spawn_blocking(move || Client::start(cfg, kc))
        .await
        .map_err(|_| "E_PANICKED")?
        .map_err(|e| code(e.code()))?;
    online(&client).await?;
    Ok(client)
}

pub async fn online(client: &Client) -> Result<(), String> {
    until(client, |s| {
        s.account.phase == AccountPhase::Ready && s.connection.status == ConnectionStatus::Online
    })
    .await
    .map(|_| ())
}

/// Waits until `pred` holds for the client's state, and answers that state.
pub async fn until(
    client: &Client,
    pred: impl Fn(&AppState) -> bool,
) -> Result<Arc<AppState>, String> {
    let mut state = client.state();
    let found = tokio::time::timeout(WAIT, state.wait_for(|s| pred(s))).await;
    match found {
        Ok(Ok(s)) => Ok(Arc::clone(&s)),
        Ok(Err(_)) => Err("E_STOPPED".to_owned()),
        Err(_) => Err("E_TIMEOUT".to_owned()),
    }
}

/// A new device of the account, signed in as the app does it, with its data under `root`.
pub async fn second_device(person: &mut Person, root: &Path) -> Result<Client, String> {
    let failed = |e: SignInError| code(&e.code());
    let kc = Arc::new(MemoryKeychain::new());
    let cfg = instance(root, &person.cfg.server.to_string())?;
    let mut sign_in = SignIn::new(cfg.clone(), kc.clone()).map_err(failed)?;
    let owed = sign_in.login(&person.username, PASSWORD).await;
    if owed.map_err(failed)? != Owed::Code {
        return Err("E_NO_CODE_ASKED".to_owned());
    }
    person.totp_last += 1; // The server takes none twice, and the next one early.
    let totp = totp_code(&person.totp_secret, person.totp_last);
    sign_in.code(&totp).await.map_err(failed)?;
    let added = sign_in.add_device(&person.recovery_key).await;
    added.map_err(failed)?;
    drop(sign_in);
    start(cfg, kc).await
}

impl Device {
    /// The client with the server's one text channel open: the device is in the channel's group when this answers.
    pub async fn open(client: Client) -> Result<Self, String> {
        let one = |s: &AppState| s.channels.iter().find(|c| c.is_text()).map(|c| c.id);
        let state = until(&client, |s| one(s).is_some()).await?;
        let channel = one(&state).ok_or("E_NO_CHANNEL")?;
        called!(client.open_channel(channel))?;
        client.open_page(channel);
        until(&client, |s| s.timelines.contains_key(&channel)).await?;
        Ok(Self { client, channel })
    }

    /// Sends `n` texts and waits until the server has stored them all. Answers their ids, in order.
    pub async fn send(&self, n: u64) -> Result<Vec<MessageId>, String> {
        let mut ids = Vec::new();
        for i in 0..n {
            let text = format!("test message {}", i + 1);
            ids.push(called!(self.client.send_text(self.channel, text))?);
        }
        for id in &ids {
            self.item(*id, |i| i.seq.is_some()).await?;
        }
        Ok(ids)
    }

    /// Sends one text, and waits until the server has it.
    pub async fn say(&self, text: &str) -> Result<MessageId, String> {
        let id = called!(self.client.send_text(self.channel, text.to_owned()))?;
        self.item(id, |i| i.seq.is_some()).await?;
        Ok(id)
    }

    /// Waits until this device shows the message `id` with `pred`.
    pub async fn item(
        &self,
        id: MessageId,
        pred: impl Fn(&TimelineItem) -> bool,
    ) -> Result<(), String> {
        until(&self.client, |s| {
            self.items(s)
                .iter()
                .any(|i| i.msg_id == Some(id) && pred(i))
        })
        .await
        .map(|_| ())
    }

    pub fn items<'a>(&self, s: &'a AppState) -> &'a [TimelineItem] {
        s.timelines
            .get(&self.channel)
            .map_or(&[], |t| t.items.as_slice())
    }

    /// Every message this device shows, oldest first, with the deleted ones: a deleted message still has its place. One
    /// it cannot read, or that is only waiting to be sent, is not shown.
    pub async fn ledger(&self) -> Result<Vec<Entry>, String> {
        for _ in 0..PAGES {
            let state = until(&self.client, |s| s.timelines.contains_key(&self.channel)).await?;
            if state.timelines[&self.channel].has_earlier {
                called!(self.client.load_earlier(self.channel))?;
                continue;
            }
            return Ok(self
                .items(&state)
                .iter()
                .filter(|i| matches!(i.state, TimelineItemState::Ok | TimelineItemState::Deleted))
                .filter_map(|i| {
                    let deleted = i.state == TimelineItemState::Deleted;
                    Some(entry(i.seq?, &i.msg_id?.0, &i.body, i.edited, deleted))
                })
                .collect());
        }
        Err("E_TOO_LONG".to_owned())
    }

    /// The epoch of the channel's group on this device.
    pub async fn epoch(&self) -> Result<u64, String> {
        let raw = try_core(&self.client.core_handle(), |c| c.groups())
            .await
            .map_err(|_| "E_CORE_POISONED")?
            .map_err(|_| "E_CORE")?;
        let rows = GroupRow::decode_all(&raw).map_err(|_| "E_DECODE")?;
        rows.iter()
            .find(|g| g.kind == 0 && g.target_id == self.channel.0)
            .map(|g| g.epoch)
            .ok_or_else(|| "E_NO_GROUP".to_owned())
    }
}

/// The ledger the store of a stopped client holds, read without starting one: nothing goes over the network.
pub fn stored_ledger(cfg: &InstanceConfig, kc: &dyn Keychain) -> Result<Vec<Entry>, String> {
    let core = open_store(cfg, kc).map_err(|_| "E_STORE")?;
    let groups = GroupRow::decode_all(&core.groups().map_err(|_| "E_CORE")?);
    let groups = groups.map_err(|_| "E_DECODE")?;
    let group = groups.iter().find(|g| g.kind == 0).ok_or("E_NO_GROUP")?;
    let mut all: Vec<Entry> = Vec::new();
    let mut before = 0;
    for _ in 0..PAGES {
        let raw = core.timeline(&group.group_id, before, 200);
        let page = Value::decode(&raw.map_err(|_| "E_CORE")?).map_err(|_| "E_DECODE")?;
        let page = page.as_array().ok_or("E_DECODE")?;
        let Some(first) = page.first() else {
            return Ok(all);
        };
        let rows: Option<Vec<Option<Entry>>> = page.iter().map(row).collect();
        let mut rows: Vec<Entry> = rows.ok_or("E_DECODE")?.into_iter().flatten().collect();
        rows.append(&mut all);
        all = rows;
        before = first
            .as_array()
            .and_then(|r| r.first())
            .and_then(Value::as_uint)
            .ok_or("E_DECODE")?;
    }
    Err("E_TOO_LONG".to_owned())
}

/// One row of `ClientCore::timeline`: `None` when it has another shape, `Some(None)` when it shows no message.
fn row(row: &Value) -> Option<Option<Entry>> {
    let r = row.as_array().filter(|r| r.len() == 22)?;
    let (seq, status) = (r[0].as_uint()?, r[3].as_uint()?);
    // 1 is a row this device cannot read.
    let Some(id) = r[9].as_bytes().filter(|_| status != 1) else {
        return Some(None);
    };
    let edited = r[12].as_uint()? > 0;
    let id = id.try_into().ok()?;
    Some(Some(entry(seq, id, r[11].as_text()?, edited, status == 2)))
}
