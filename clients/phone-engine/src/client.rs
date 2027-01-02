//! One running account: its state for the screens, opening, reading and writing in a conversation, and its end.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use dilla_client::features::sending::Post;
use dilla_client::seams::{InstanceConfig, InstanceId};
use dilla_client::state::{AppState, ChannelId, MessageId};
use dilla_client::{Client, ClientError, StoreProbe};
use tokio::sync::oneshot;

use crate::changes::Changes;
use crate::engine::{lock, runtime};
use crate::slot::{Held, Slot};
use crate::views::{self, ConversationView, DmsView, HomeView, Page, Phase, StatusView};
use crate::{CALL_LIMIT, EngineError, Keys, client_code, id, refused};

#[derive(uniffi::Object)]
pub struct PhoneClient {
    client: Mutex<Option<Client>>,
    pub(crate) changes: Changes,
    open: Mutex<Option<ChannelId>>,
    /// What the engine knows of the pages beyond the client's state: their last `open` and `load_earlier`.
    pages: Mutex<HashMap<ChannelId, Page>>,
    pub(crate) waits: tokio::runtime::Runtime,
    /// The instance's owner, where this client is the entry of `token` (with the instance's hold) until it is settled.
    slot: Arc<Slot>,
    instance: InstanceId,
    cfg: InstanceConfig,
    token: u64,
    /// The removal flag of this client's entry, shared with the slot: set the moment this client sees `Revoked`.
    revoked: Arc<std::sync::atomic::AtomicBool>,
    /// This enrolment's nonce (the folder's `phone-enrolment` as it was at the start): only this enrolment is ever
    /// erased by this client.
    nonce: Option<String>,
    /// Says when no file of the store is open any more, also after the client was taken and while it drains.
    probe: StoreProbe,
    /// The last status, once the device was removed and its store erased (or the erase failed, with its code).
    ended: Mutex<Option<StatusView>>,
    /// The phone's call (SURFACE.md, "Voice, v1"): owned here, ended first in [`PhoneClient::wind_up`].
    #[cfg(feature = "voice")]
    pub(crate) voice: crate::voice::VoiceSlot,
}

fn channel(text: &str) -> Result<ChannelId, EngineError> {
    id(text).map(ChannelId)
}

impl PhoneClient {
    /// Starts the client of the entry `token` that [`Slot::begin`] made (`Starting`). In time, it is `Running`. A start
    /// that failed is settled at once (a removed device's instance erased); one that timed out stays `Starting`,
    /// abandoned, and its thread, when it ends, stops what it made and leaves it `Stopping` for the next settle. Every
    /// step is under the slot's one mutex, so the answer and the giving-up can never miss each other.
    pub(crate) fn start(
        cfg: InstanceConfig,
        keys: Arc<Keys>,
        slot: Arc<Slot>,
        token: u64,
    ) -> Result<Arc<Self>, EngineError> {
        let instance = cfg.id;
        let own_cfg = cfg.clone();
        // A start that never ran: always `Stopping` first, its removal (if the instance refused it) on the entry's flag,
        // then settled; a settle that fails is the answer, never hidden.
        let failed = |code: &str| {
            let mut entries = slot.entries();
            if code == "E_REVOKED" {
                Slot::flag(&mut entries, instance, token).store(true, Ordering::Release);
            }
            Slot::to(&mut entries, instance, token, Held::Stopping(None));
            match slot.settle(&mut entries, instance, Some(token)) {
                Ok(_) => refused(code),
                Err(e) => e,
            }
        };
        let Ok(waits) = runtime() else {
            return Err(failed("E_RUNTIME"));
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let late = slot.clone();
        let spawned = std::thread::Builder::new()
            .name("phone-engine-start".into())
            .spawn(move || {
                // `Client::start` reads the keystore and takes the store's locks: a keystore that never answers must not
                // hold the engine for good.
                let started = Client::start(cfg, keys);
                let mut entries = late.entries();
                if Slot::abandoned(&mut entries, instance, token) {
                    // Nobody waits for it: stopped, and settled here (a removed device's erase written down and done);
                    // what cannot be done yet stays for the next settle or listing.
                    if started
                        .as_ref()
                        .err()
                        .is_some_and(|e| client_code(e.code()) == "E_REVOKED")
                    {
                        Slot::flag(&mut entries, instance, token).store(true, Ordering::Release);
                    }
                    let probe = started.as_ref().ok().map(Client::store_probe);
                    if let Ok(client) = started {
                        client.stop();
                    }
                    Slot::to(&mut entries, instance, token, Held::Stopping(probe));
                    // Nobody to tell: what fails stays held and owed (the flag) for the next settle or listing.
                    let _ = late.settle(&mut entries, instance, Some(token));
                } else {
                    let _ = tx.send(started);
                }
            });
        if spawned.is_err() {
            return Err(failed("E_RUNTIME"));
        }
        let client = match rx.recv_timeout(CALL_LIMIT) {
            Ok(Ok(client)) => client,
            Ok(Err(e)) => {
                let code = client_code(e.code());
                // A device the instance removed: its instance is erased before the answer.
                return Err(failed(&code));
            }
            Err(_) => {
                let mut entries = slot.entries();
                match rx.try_recv() {
                    // It came while the lock was taken: stopped, and left for the next settle.
                    Ok(Ok(client)) => {
                        let probe = client.store_probe();
                        client.stop();
                        Slot::to(&mut entries, instance, token, Held::Stopping(Some(probe)));
                    }
                    Ok(Err(e)) => {
                        if client_code(e.code()) == "E_REVOKED" {
                            Slot::flag(&mut entries, instance, token)
                                .store(true, Ordering::Release);
                        }
                        Slot::to(&mut entries, instance, token, Held::Stopping(None));
                        // The answer is the timeout; what fails here stays held and owed (the flag).
                        let _ = slot.settle(&mut entries, instance, Some(token));
                    }
                    Err(_) => Slot::to(
                        &mut entries,
                        instance,
                        token,
                        Held::Starting { abandoned: true },
                    ),
                }
                return Err(refused("E_TIMEOUT"));
            }
        };
        let (revoked, nonce) = {
            let mut entries = slot.entries();
            Slot::to(&mut entries, instance, token, Held::Running);
            // Under the hold: this enrolment's nonce, made now if the folder has none.
            (
                Slot::flag(&mut entries, instance, token),
                crate::slot::enrolment(&own_cfg),
            )
        };
        client.dms().start();
        // The voice list follows the instance from the start: Home's voice rows and the previews read it.
        #[cfg(feature = "voice")]
        client.voice().start();
        let probe = client.store_probe();
        let changes = Changes::new(client.state());
        Ok(Arc::new(Self {
            client: Mutex::new(Some(client)),
            changes,
            open: Mutex::new(None),
            pages: Mutex::new(HashMap::new()),
            waits,
            slot,
            instance,
            cfg: own_cfg,
            token,
            revoked,
            nonce,
            probe,
            ended: Mutex::new(None),
            #[cfg(feature = "voice")]
            voice: crate::voice::VoiceSlot::default(),
        }))
    }

    /// Tests (the live ones, feature `testing`): the store reads as still open, as a stopped client's that drains, until
    /// `false`. Not in the shipped library.
    #[cfg(any(test, feature = "testing"))]
    #[doc(hidden)]
    pub fn hold_store_open(&self, on: bool) {
        self.slot.hold_open(on);
    }

    pub(crate) fn is_running(&self) -> bool {
        lock(&self.client).is_some()
    }

    pub(crate) fn with<T>(&self, f: impl FnOnce(&Client) -> T) -> Result<T, EngineError> {
        let client = lock(&self.client);
        let client = client.as_ref().ok_or_else(|| refused("E_STOPPED"))?;
        Ok(f(client))
    }

    /// The answer of a client call within the engine's limit.
    pub(crate) fn answered<T>(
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

    pub(crate) fn state(&self) -> Arc<AppState> {
        self.changes.latest()
    }

    /// Sets the entry's removal flag the moment the client's state says `Revoked`; it is never cleared here.
    fn note_revoked(&self) {
        if views::status(&self.state()).phase == Phase::Revoked {
            self.revoked.store(true, Ordering::Release);
        }
    }

    /// Stops the client, if it still runs, then the one way out ([`Slot::settle`]), which reads the entry's removal flag
    /// once the store has closed. When the entry went without an erase and the device was removed, this client erases its
    /// own enrolment ([`Slot::erase_owned`]). Answers whether the instance is erased by now (or nothing is owed).
    fn wind_up(&self) -> Result<bool, EngineError> {
        // The call first (SURFACE.md, "The call is PhoneClient's"): no new join, the call left, its media and keys gone,
        // before the client stops or a removed device's store is erased.
        #[cfg(feature = "voice")]
        self.end_voice();
        #[cfg(all(feature = "voice", feature = "testing"))]
        if let Some(hook) = crate::engine::lock(&self.voice.after_end_voice).take() {
            hook();
        }
        self.note_revoked();
        let client = lock(&self.client).take();
        if let Some(client) = client {
            client.stop();
        }
        // What a drain may still have brought.
        self.note_revoked();
        let settled = {
            let mut entries = self.slot.entries();
            Slot::to(
                &mut entries,
                self.instance,
                self.token,
                Held::Stopping(Some(self.probe.clone())),
            );
            self.slot
                .settle(&mut entries, self.instance, Some(self.token))?
        };
        self.note_revoked();
        if settled || !self.revoked.load(Ordering::Acquire) || self.slot.erased(&self.cfg) {
            return Ok(true);
        }
        // Removed, and the entry went without an erase: this enrolment's own, under a hold of its own. Done only when
        // erased, or a newer enrolment was positively read; anything else is not done (said, and tried again).
        match self.slot.erase_owned(&self.cfg, self.nonce.as_deref())? {
            crate::slot::Owned::Erased | crate::slot::Owned::NewerEnrolment => Ok(true),
            crate::slot::Owned::Unknown => Err(refused("E_STORE")),
        }
    }

    /// The status as the screens read it. A removed device (`Revoked`, which a deleted account is too) is erased first:
    /// the client stops and, once its store has closed, its key, folder and entry go under the hold it took at its start,
    /// as removing the instance does. Only then is `Revoked` reported; with `failure` the code while the erase is not done
    /// (fail closed: the instance stays held and unlisted, and the next reading, `remove`, `start` or `signIn` tries again).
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
        self.revoked.store(true, Ordering::Release);
        // Done only when the instance is erased (by this settle, a listing, or this client's own erase): never on an entry
        // that went without one.
        match self.wind_up() {
            Ok(true) => {
                *ended = Some(view.clone());
                view
            }
            Ok(_) => StatusView {
                failure: Some("E_STORE".to_owned()),
                ..view
            },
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

    /// What "Copy text" copies of the message `key` (a row's `key`): the desktop's rule ([`views::copy_text`]): a spoiler
    /// not in `revealed_spoilers` (the numbers of the spoilers the person has opened) as `||spoiler||`, a mention as its
    /// name, the text cleaned of bidi controls. `None` for a message the page does not hold.
    pub fn copy_text(
        &self,
        conversation_id: String,
        key: String,
        revealed_spoilers: Vec<u32>,
    ) -> Result<Option<String>, EngineError> {
        let id = channel(&conversation_id)?;
        let page = lock(&self.pages).get(&id).cloned();
        let view = views::conversation(&self.state(), id, 0, page.as_ref());
        Ok(view.and_then(|v| {
            v.rows.into_iter().find_map(|r| match r {
                views::RowView::Message { message } if message.key == key => {
                    Some(views::copy_text(&message.body, &revealed_spoilers))
                }
                _ => None,
            })
        }))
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

    /// Ends the client and returns once no file of its store is open (at most five seconds, then `E_STILL_OPEN`; asked again,
    /// it waits again). A removed device's instance is erased here too before its hold goes.
    pub fn stop(&self) -> Result<(), EngineError> {
        let has = Slot::has(&mut self.slot.entries(), self.instance, self.token);
        if !self.is_running() && !has {
            return Err(refused("E_STOPPED"));
        }
        self.wind_up().map(drop)
    }
}

impl Drop for PhoneClient {
    /// An object the app let go of.
    fn drop(&mut self) {
        // As a stop: waits for the store (at most five seconds) and erases what is owed. What cannot be done now stays
        // written down, for the next settle or listing.
        let _ = self.wind_up();
    }
}
