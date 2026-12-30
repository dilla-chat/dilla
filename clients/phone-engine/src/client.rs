//! One running account: its state for the screens, opening, reading and writing in a conversation, and its end.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dilla_client::features::sending::Post;
use dilla_client::instances::InstanceGuard;
use dilla_client::seams::InstanceConfig;
use dilla_client::state::{AppState, ChannelId, MessageId};
use dilla_client::{Client, ClientError, StoreProbe};
use tokio::sync::oneshot;

use crate::changes::Changes;
use crate::engine::{lock, runtime};
use crate::views::{self, ConversationView, DmsView, HomeView, Page, Phase, StatusView};
use crate::{CALL_LIMIT, EngineError, Keys, client_code, id, refused};

/// How long `stop` waits for the store's files to close.
const STOP_LIMIT: Duration = Duration::from_secs(5);

#[derive(uniffi::Object)]
pub struct PhoneClient {
    client: Mutex<Option<Client>>,
    changes: Changes,
    open: Mutex<Option<ChannelId>>,
    /// What the engine knows of the pages beyond the client's state: their last `open` and `load_earlier`.
    pages: Mutex<HashMap<ChannelId, Page>>,
    waits: tokio::runtime::Runtime,
    /// What erasing a removed device needs: the engine's folder, this instance and the keystore.
    home: (PathBuf, InstanceConfig, Arc<Keys>),
    /// The instance's hold (`Instances::hold`), from the start until the store has closed: no other start, sign-in or
    /// removal of the instance runs meanwhile, so an erase under it can only take this enrolment.
    hold: Mutex<Option<InstanceGuard>>,
    /// Says when no file of the store is open any more, also after the client was taken and while it drains.
    probe: StoreProbe,
    /// The last status, once the device was removed and its store erased (or the erase failed, with its code).
    ended: Mutex<Option<StatusView>>,
    /// Tests: the store reads as open (a client that still drains) while this is set.
    held_open: std::sync::atomic::AtomicBool,
}

fn channel(text: &str) -> Result<ChannelId, EngineError> {
    id(text).map(ChannelId)
}

/// Waits, without a limit, until `probe` says the store closed, then lets the hold go: for a client nobody waits for (a
/// start that came too late, an object the app let go of before its store closed).
fn release_when_closed(probe: StoreProbe, hold: InstanceGuard) {
    let wait = move || {
        while !probe.is_closed() {
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(hold);
    };
    // Without a thread of its own the hold goes with this one: still never before the store closed.
    if let Err(e) = std::thread::Builder::new()
        .name("phone-engine-release".into())
        .spawn(wait)
    {
        drop(e);
    }
}

/// A start that did not give a client: its code, and the instance's hold when the start is over (`None` while a start
/// that timed out still runs: it keeps the hold until its store has closed).
pub(crate) type Failed = (EngineError, Option<InstanceGuard>);

impl PhoneClient {
    pub(crate) fn start(
        cfg: InstanceConfig,
        keys: Arc<Keys>,
        root: PathBuf,
        hold: InstanceGuard,
    ) -> Result<Arc<Self>, Failed> {
        let home = (root, cfg.clone(), keys.clone());
        let waits = runtime().map_err(|e| (e, None))?;
        // `Client::start` reads the keystore and takes the store's locks: a keystore that never answers must not hold the
        // engine for good. A start that comes too late is stopped where it ends, and its hold goes once its store closed.
        let (tx, rx) = std::sync::mpsc::channel();
        let started = std::thread::Builder::new()
            .name("phone-engine-start".into())
            .spawn(move || {
                let started = Client::start(cfg, keys);
                // Too late: stopped, and its hold goes once its store has closed. A failed one's goes now.
                if let Err(std::sync::mpsc::SendError((Ok(late), hold))) = tx.send((started, hold))
                {
                    let probe = late.store_probe();
                    late.stop();
                    release_when_closed(probe, hold);
                }
            });
        if started.is_err() {
            return Err((refused("E_RUNTIME"), None));
        }
        let (client, hold) = match rx.recv_timeout(CALL_LIMIT) {
            Ok((Ok(client), hold)) => (client, hold),
            Ok((Err(e), hold)) => return Err((refused(client_code(e.code())), Some(hold))),
            Err(_) => return Err((refused("E_TIMEOUT"), None)),
        };
        client.dms().start();
        let probe = client.store_probe();
        let changes = Changes::new(client.state());
        Ok(Arc::new(Self {
            client: Mutex::new(Some(client)),
            changes,
            open: Mutex::new(None),
            pages: Mutex::new(HashMap::new()),
            waits,
            home,
            hold: Mutex::new(Some(hold)),
            probe,
            ended: Mutex::new(None),
            held_open: std::sync::atomic::AtomicBool::new(false),
        }))
    }

    /// Tests (the live ones): the store reads as still open, as a stopped client's that drains, until `false`.
    #[doc(hidden)]
    pub fn hold_store_open(&self, on: bool) {
        self.held_open
            .store(on, std::sync::atomic::Ordering::Release);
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
            Ok(Ok(done)) => done.map_err(|e| refused(client_code(e.code()))),
            Ok(Err(_)) => Err(refused("E_STOPPED")),
            Err(_) => Err(refused("E_TIMEOUT")),
        }
    }

    fn state(&self) -> Arc<AppState> {
        self.changes.latest()
    }

    /// No file of the store is open: the client is gone and nothing of it holds the store any more.
    fn store_closed(&self) -> bool {
        !self.held_open.load(std::sync::atomic::Ordering::Acquire)
            && !self.is_running()
            && self.probe.is_closed()
    }

    /// Waits until [`Self::store_closed`], at most [`STOP_LIMIT`] (`E_STILL_OPEN`).
    fn drained(&self) -> Result<(), EngineError> {
        let begun = Instant::now();
        while !self.store_closed() {
            if begun.elapsed() > STOP_LIMIT {
                return Err(refused("E_STILL_OPEN"));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }

    /// Ends the client, if it still runs; [`Self::drained`] says when its store has closed.
    fn shut(&self) {
        let client = lock(&self.client).take();
        if let Some(client) = client {
            client.stop();
        }
    }

    /// Lets the instance's hold go once the store has closed; `E_STILL_OPEN` (the hold kept) until then.
    fn release(&self) -> Result<(), EngineError> {
        self.drained()?;
        lock(&self.hold).take();
        Ok(())
    }

    /// The status as the screens read it. A removed device (`Revoked`, which a deleted account is too) is erased first:
    /// the client stops, then, once its store has closed and under the hold it took at its start, its key, folder and
    /// entry go, as removing the instance does. Only then is `Revoked` reported; with `failure` the code while the erase
    /// is not done (tried again at the next reading while the hold is kept; after a `stop` let it go, `E_STOPPED`, and
    /// `Engine.remove` erases it).
    fn settled(&self) -> StatusView {
        if let Some(done) = lock(&self.ended).clone() {
            return done;
        }
        let view = views::status(&self.state());
        if view.phase != Phase::Revoked {
            return view;
        }
        let mut ended = lock(&self.ended);
        if let Some(done) = ended.clone() {
            return done;
        }
        let (root, cfg, keys) = &self.home;
        self.shut();
        // Only once nothing holds the store (a client stopped earlier may still drain): never under an open SQLite. And
        // only under this client's own hold: with it let go, another enrolment may have come.
        let erased = self.drained().and_then(|()| {
            let hold = lock(&self.hold);
            if hold.is_none() {
                return Err(refused("E_STOPPED"));
            }
            crate::engine::erase_held(root, cfg, keys)
        });
        match erased {
            Ok(()) => {
                lock(&self.hold).take();
                *ended = Some(view.clone());
                view
            }
            // Not erased yet (E_STILL_OPEN, E_KEYSTORE, …): said, and tried again at the next reading.
            Err(EngineError::Refused { code, .. }) => StatusView {
                failure: Some(code),
                ..view
            },
        }
    }

    /// Changes the engine's record of page `id`, and tells the loop.
    fn page(&self, id: ChannelId, f: impl FnOnce(&mut Page)) {
        f(lock(&self.pages).entry(id).or_default());
        self.changes.poke();
    }

    fn is_dm(&self, id: ChannelId) -> bool {
        self.state().dms.all().iter().any(|d| d.id == id)
    }
}

#[uniffi::export]
impl PhoneClient {
    /// A number when something changed since the last answer, `None` after `wait_ms` (at most 60 s) without a change,
    /// `E_STOPPED` after `stop`. The other calls never wait for it.
    pub fn next_change(&self, wait_ms: u64) -> Result<Option<u64>, EngineError> {
        if !self.is_running() {
            return Err(refused("E_STOPPED"));
        }
        let changed = self.changes.next(&self.waits, wait_ms)?;
        // A removal is settled at once, whether or not the loop reads the status.
        if changed.is_some() && self.settled().phase == Phase::Revoked {
            return Err(refused("E_STOPPED"));
        }
        Ok(changed)
    }

    /// The account's status. Once the device was removed, its store and key are erased before `Revoked` is answered.
    pub fn status(&self) -> StatusView {
        self.settled()
    }

    pub fn home(&self) -> HomeView {
        views::home(&self.state())
    }

    /// The DM list; each row's day is worked out for `utc_offset_minutes`, from now.
    pub fn dms(&self, utc_offset_minutes: i32) -> DmsView {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        views::dms(&self.state(), utc_offset_minutes, now)
    }

    /// Opens a channel or a DM for reading; opening another closes the last. Answers when its group is joined.
    pub fn open(&self, conversation_id: String) -> Result<(), EngineError> {
        let id = channel(&conversation_id)?;
        let dm = self.is_dm(id);
        let last = lock(&self.open).replace(id);
        if let Some(last) = last.filter(|l| *l != id) {
            lock(&self.pages).remove(&last);
        }
        // A new open: what the last one said is no longer so.
        self.page(id, |p| *p = Page::default());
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
        let done = self.answered(answer);
        if let Err(EngineError::Refused { code, .. }) = &done {
            self.page(id, |p| p.open_failure = Some(code.clone()));
        }
        done
    }

    pub fn close(&self, conversation_id: String) -> Result<(), EngineError> {
        let id = channel(&conversation_id)?;
        let mut open = lock(&self.open);
        if *open == Some(id) {
            *open = None;
        }
        lock(&self.pages).remove(&id);
        self.with(|c| c.close_page(id))
    }

    /// `None` while the engine has no page of it.
    pub fn conversation(
        &self,
        conversation_id: String,
        utc_offset_minutes: i32,
    ) -> Result<Option<ConversationView>, EngineError> {
        let id = channel(&conversation_id)?;
        let page = lock(&self.pages).get(&id).cloned();
        Ok(views::conversation(
            &self.state(),
            id,
            utc_offset_minutes,
            page.as_ref(),
        ))
    }

    pub fn load_earlier(&self, conversation_id: String) -> Result<(), EngineError> {
        let id = channel(&conversation_id)?;
        self.page(id, |p| {
            p.loading_earlier = true;
            p.earlier_failed = false;
        });
        let done = self
            .with(|c| c.load_earlier(id))
            .and_then(|answer| self.answered(answer));
        self.page(id, |p| {
            p.loading_earlier = false;
            p.earlier_failed = done.is_err();
        });
        done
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
    /// Ends the client; its hold on the instance goes once its store has closed. A stop that answered `E_STILL_OPEN` may be
    /// asked again: it waits again, and lets the hold go then.
    pub fn stop(&self) -> Result<(), EngineError> {
        let client = lock(&self.client).take();
        match client {
            Some(client) => client.stop(),
            None if lock(&self.hold).is_none() => return Err(refused("E_STOPPED")),
            None => {}
        }
        self.release()
    }
}

impl Drop for PhoneClient {
    /// An object the app let go of: its client stops, and its hold goes only once the store has closed.
    fn drop(&mut self) {
        self.shut();
        if let Some(hold) = lock(&self.hold).take() {
            release_when_closed(self.probe.clone(), hold);
        }
    }
}
