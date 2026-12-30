//! One running account: its state for the screens, opening, reading and writing in a conversation, and its end.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dilla_client::features::sending::Post;
use dilla_client::seams::InstanceConfig;
use dilla_client::state::{AppState, ChannelId, MessageId};
use dilla_client::{Client, ClientError};
use tokio::sync::{oneshot, watch};

use crate::engine::{lock, runtime};
use crate::views::{self, ConversationView, DmsView, HomeView, StatusView};
use crate::{CALL_LIMIT, EngineError, Keys, id, refused};

/// How long `stop` waits for the store's files to close.
const STOP_LIMIT: Duration = Duration::from_secs(5);

#[derive(uniffi::Object)]
pub struct PhoneClient {
    client: Mutex<Option<Client>>,
    states: Mutex<watch::Receiver<Arc<AppState>>>,
    /// The last state handed out, for the reads between two changes.
    last: Mutex<Arc<AppState>>,
    /// Counts the changes `next_change` answered.
    changes: Mutex<u64>,
    open: Mutex<Option<ChannelId>>,
    waits: tokio::runtime::Runtime,
}

fn channel(text: &str) -> Result<ChannelId, EngineError> {
    id(text).map(ChannelId)
}

impl PhoneClient {
    pub(crate) fn start(cfg: InstanceConfig, keys: Arc<Keys>) -> Result<Arc<Self>, EngineError> {
        let waits = runtime()?;
        let client = Client::start(cfg, keys).map_err(|e| refused(e.code()))?;
        client.dms().start();
        let states = client.state();
        let last = states.borrow().clone();
        Ok(Arc::new(Self {
            client: Mutex::new(Some(client)),
            states: Mutex::new(states),
            last: Mutex::new(last),
            changes: Mutex::new(0),
            open: Mutex::new(None),
            waits,
        }))
    }

    pub(crate) fn is_running(&self) -> bool {
        lock(&self.client).is_some()
    }

    fn with<T>(&self, f: impl FnOnce(&Client) -> T) -> Result<T, EngineError> {
        let client = lock(&self.client);
        let client = client.as_ref().ok_or_else(|| refused("E_STOPPED"))?;
        Ok(f(client))
    }

    /// The answer of a client call within the engine's limit.
    fn answered<T>(
        &self,
        answer: oneshot::Receiver<Result<T, ClientError>>,
    ) -> Result<T, EngineError> {
        match self
            .waits
            .block_on(async { tokio::time::timeout(CALL_LIMIT, answer).await })
        {
            Ok(Ok(done)) => done.map_err(|e| refused(e.code())),
            Ok(Err(_)) => Err(refused("E_STOPPED")),
            Err(_) => Err(refused("E_TIMEOUT")),
        }
    }

    fn state(&self) -> Arc<AppState> {
        let fresh = lock(&self.states).borrow().clone();
        *lock(&self.last) = fresh.clone();
        fresh
    }

    fn is_dm(&self, id: ChannelId) -> bool {
        self.state().dms.all().iter().any(|d| d.id == id)
    }
}

#[uniffi::export]
impl PhoneClient {
    /// A number when something changed since the last answer, `None` after `wait_ms` without a change.
    pub fn next_change(&self, wait_ms: u64) -> Option<u64> {
        let mut states = lock(&self.states);
        let wait = Duration::from_millis(wait_ms);
        let changed = self
            .waits
            .block_on(async { tokio::time::timeout(wait, states.changed()).await });
        if !matches!(changed, Ok(Ok(()))) {
            return None;
        }
        *lock(&self.last) = states.borrow_and_update().clone();
        drop(states);
        let mut n = lock(&self.changes);
        *n += 1;
        Some(*n)
    }

    pub fn status(&self) -> StatusView {
        views::status(&self.state())
    }

    pub fn home(&self) -> HomeView {
        views::home(&self.state())
    }

    pub fn dms(&self) -> DmsView {
        views::dms(&self.state())
    }

    /// Opens a channel or a DM for reading; opening another closes the last. Answers when its group is joined.
    pub fn open(&self, conversation_id: String) -> Result<(), EngineError> {
        let id = channel(&conversation_id)?;
        let dm = self.is_dm(id);
        let last = lock(&self.open).replace(id);
        let answer = self.with(|c| {
            if let Some(last) = last.filter(|l| *l != id) {
                c.close_page(last);
            }
            c.open_page(id);
            if dm {
                c.dms().open(id)
            } else {
                c.open_channel(id)
            }
        })?;
        self.answered(answer)
    }

    pub fn close(&self, conversation_id: String) -> Result<(), EngineError> {
        let id = channel(&conversation_id)?;
        let mut open = lock(&self.open);
        if *open == Some(id) {
            *open = None;
        }
        self.with(|c| c.close_page(id))
    }

    /// `None` while the engine has no page of it.
    pub fn conversation(
        &self,
        conversation_id: String,
        utc_offset_minutes: i32,
    ) -> Result<Option<ConversationView>, EngineError> {
        let id = channel(&conversation_id)?;
        Ok(views::conversation(&self.state(), id, utc_offset_minutes))
    }

    pub fn load_earlier(&self, conversation_id: String) -> Result<(), EngineError> {
        let id = channel(&conversation_id)?;
        let answer = self.with(|c| c.load_earlier(id))?;
        self.answered(answer)
    }

    pub fn mark_read(&self, conversation_id: String) -> Result<(), EngineError> {
        let id = channel(&conversation_id)?;
        let answer = self.with(|c| c.mark_read(id))?;
        self.answered(answer)
    }

    /// Sends `text`, as an answer to `reply_to` if it is given. Answers the new message's id once it is in the outbox.
    /// A refusal before that is an error, and `take_back` gives the text again.
    pub fn send(
        &self,
        conversation_id: String,
        text: String,
        reply_to: Option<String>,
    ) -> Result<String, EngineError> {
        let id = channel(&conversation_id)?;
        let reply = reply_to
            .as_deref()
            .map(crate::id)
            .transpose()?
            .map(MessageId);
        let dm = self.is_dm(id);
        let answer = self.with(|c| {
            // As the desktop does (shell.rs): the text is held until the outbox has it, and comes back if it is refused.
            let held = c.messages().hold(&Post {
                channel: id,
                typed: &text,
                body: &text,
                files: &[],
                reply,
            });
            held.run(|| match reply {
                Some(to) => c.threads().reply(id, to, text.clone()),
                None if dm => c.dms().send_text(id, text.clone()),
                None => c.send_text(id, text.clone()),
            })
        })?;
        self.answered(answer).map(|m| m.hex())
    }

    /// The text of a message the engine gave back, once.
    pub fn take_back(&self, conversation_id: String) -> Result<Option<String>, EngineError> {
        let id = channel(&conversation_id)?;
        self.with(|c| c.messages().take_back(id, String::new))
    }

    pub fn react(
        &self,
        conversation_id: String,
        message_id: String,
        emoji: String,
        on: bool,
    ) -> Result<(), EngineError> {
        let id = channel(&conversation_id)?;
        let msg = MessageId(crate::id(&message_id)?);
        let answer = self.with(|c| c.reactions().react(id, msg, &emoji, on))?;
        self.answered(answer)
    }

    pub fn reconnect(&self) -> Result<(), EngineError> {
        self.with(Client::reconnect)
    }

    /// Ends the client and returns once no connection to its store is open, at most after five seconds (`E_STILL_OPEN`).
    pub fn stop(&self) -> Result<(), EngineError> {
        let client = lock(&self.client)
            .take()
            .ok_or_else(|| refused("E_STOPPED"))?;
        let store = client.store_probe();
        client.stop();
        let begun = Instant::now();
        while !store.is_closed() {
            if begun.elapsed() > STOP_LIMIT {
                return Err(refused("E_STILL_OPEN"));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }
}
