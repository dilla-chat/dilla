use crate::transfer::{self, Command as TransferCommand, Transfer};
use crate::{
    state::{self, StateError},
    store::{Store, StoreError},
};
use dilla_core::{
    bot::{HELPER_MAX, HELPER_PAYLOAD_MAX, HelperRequest, HelperResponse},
    cbor::{Encoder, decode_strict},
    client::ClientCore,
    ids::MsgId,
};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use zeroize::{Zeroize, Zeroizing};

/// The time from one refill of the search index to the next.
const SEARCH_REFILL: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, thiserror::Error)]
pub enum HelperError {
    #[error("invalid helper request")]
    Invalid,
    #[error("helper operation is unavailable")]
    Unavailable,
    #[error("helper operation failed")]
    Internal,
}

pub struct Helper {
    state_dir: PathBuf,
    store: Option<Store>,
    core: Option<ClientCore>,
    transfer: Option<Transfer>,
    /// The health probe's reply secrets (ops 25 and 26), in memory only and bounded.
    probe_replies: dilla_core::bot::command::ReplyTable,
    /// How many posts of the Bot's own waited in the store's outbox after the last operation.
    posts_waiting: i64,
    /// Whether the store's log may hold a post, or its hash, that the tables no longer hold: it is to be emptied.
    log_holds_posts: bool,
    /// When the search index is filled anew next; `None`: as soon as the store is open.
    search_refill: Option<Instant>,
}

impl Helper {
    pub fn new(state_dir: impl AsRef<Path>) -> Self {
        Self {
            state_dir: state_dir.as_ref().to_path_buf(),
            store: None,
            core: None,
            transfer: None,
            probe_replies: Default::default(),
            posts_waiting: 0,
            log_holds_posts: false,
            search_refill: None,
        }
    }

    pub(crate) fn dispatch(
        &mut self,
        input: &[u8],
    ) -> Result<(u64, Zeroizing<Vec<u8>>, bool), HelperError> {
        let (id, operation, payload) = decode_request(input).map_err(|_| HelperError::Invalid)?;
        let result = self.dispatch_operation(operation, &payload, *id.as_bytes());
        if operation == 16 && matches!(result, Err(DispatchError::Invalid)) {
            self.transfer = None;
        }
        // An open may find the log of a helper that was killed; a settled or refused post has just left the tables.
        self.log_holds_posts |= matches!(operation, 1 | 8) || operation == 7 && result.is_err();
        if let Some(store) = &self.store {
            // Any other operation can take one too: the group's own feed settles it, or the Bot is out of the group.
            if (self.posts_waiting > 0 || matches!(operation, 1 | 7))
                && let Some(waiting) = crate::command::posts_waiting(store)
            {
                self.log_holds_posts |= waiting < self.posts_waiting;
                self.posts_waiting = waiting;
            }
            if self.log_holds_posts {
                self.log_holds_posts = !crate::command::empty_log_of_posts(store);
            }
        }
        let (mut status, payload, shutdown) = match result {
            Ok((body, stop)) => (0, body, stop),
            Err(DispatchError::Invalid) => (1, empty(), false),
            Err(DispatchError::Forbidden) => (2, empty(), false),
            Err(DispatchError::Conflict) => (4, empty(), false),
            Err(DispatchError::Unavailable) => (5, empty(), false),
            Err(DispatchError::Busy) => (6, empty(), false),
            Err(DispatchError::NotFound) => (7, empty(), false),
            Err(DispatchError::Upgrade) => (8, empty(), false),
            Err(DispatchError::Internal) => (9, empty(), false),
        };
        let mut response = HelperResponse {
            request_id: id,
            status,
            payload: payload.to_vec(),
        };
        let encoded = match response.encode() {
            Ok(encoded) => encoded,
            Err(_) if operation == 6 => {
                // A successful MLS mutation may have committed an upload intent whose exact
                // result exceeds the direct helper frame. Surface that transport limit; the
                // caller can recover the original bytes through suboperation 20.
                response.payload.zeroize();
                response.status = 5;
                response.payload = empty().to_vec();
                status = 5;
                response.encode().map_err(|_| HelperError::Internal)?
            }
            Err(_) => {
                response.payload.zeroize();
                return Err(HelperError::Internal);
            }
        };
        response.payload.zeroize();
        Ok((status, Zeroizing::new(encoded), shutdown))
    }

    fn dispatch_operation(
        &mut self,
        op: u64,
        payload: &[u8],
        request_id: [u8; 16],
    ) -> Result<(Zeroizing<Vec<u8>>, bool), DispatchError> {
        if self.transfer.is_some()
            && op != 15
            && op != 16
            && !(op == 6 && self.transfer.as_ref().is_some_and(Transfer::is_running))
        {
            return Err(DispatchError::Busy);
        }
        if op == 1 {
            return self.open(payload).map(|b| (b, false));
        }
        if op == 15 {
            decode_strict(payload, |d| {
                d.array(0)?;
                Ok(())
            })
            .map_err(|_| DispatchError::Invalid)?;
            if self.core.is_none() {
                return Err(DispatchError::Invalid);
            }
            return Ok((empty(), true));
        }
        if self.core.is_none() {
            return Err(DispatchError::Invalid);
        }
        match op {
            2 => self.bootstrap(payload),
            3 => self.complete(payload),
            4 => self.session(payload),
            5 => self.keypackage_intent(payload),
            10 => self.removal(payload),
            11 => state::get(self.store.as_ref().expect("opened"), payload)
                .map(|v| (Zeroizing::new(v), false))
                .map_err(Into::into),
            12 => state::transaction(self.store.as_mut().expect("opened"), payload)
                .map(|v| (Zeroizing::new(v), false))
                .map_err(Into::into),
            6 => crate::group_adapter::dispatch(
                self.core.as_mut().expect("opened"),
                self.store.as_ref().expect("opened").bind(),
                payload,
            )
            .map(|v| (v, false)),
            13 => crate::group_adapter::cursor_ack(
                self.core.as_mut().expect("opened"),
                self.store.as_ref().expect("opened").bind(),
                payload,
            )
            .map(|v| (v, false)),
            7 => self.prepare_send(payload),
            8 => self.send_receipt(payload),
            9 => self.call_media_epoch(payload),
            14 => self.keypackage_resolve(payload),
            16 => self.group_transfer(payload, request_id),
            19 => self.call_join_check(payload),
            20 => self.call_group_forget(payload),
            21 => crate::command::op_key_current(
                self.store.as_ref().expect("opened"),
                self.core.as_ref().expect("opened"),
                payload,
            )
            .map(|v| (v, false)),
            22 => crate::command::op_open(
                self.store.as_ref().expect("opened"),
                self.core.as_ref().expect("opened"),
                payload,
            )
            .map(|v| (v, false)),
            23 => crate::command::op_reply_seal(payload).map(|v| (v, false)),
            24 => crate::command::op_device_list_ingest(
                self.store.as_ref().expect("opened"),
                self.core.as_mut().expect("opened"),
                payload,
            )
            .map(|v| (v, false)),
            25 => crate::command::op_probe_seal(
                self.store.as_ref().expect("opened"),
                self.core.as_ref().expect("opened"),
                &mut self.probe_replies,
                payload,
            )
            .map(|v| (v, false)),
            26 => {
                crate::command::op_probe_open(&mut self.probe_replies, payload).map(|v| (v, false))
            }
            27 => self.group_forget(payload),
            // 17 and 18 were the removal feed's; their numbers are not given out again.
            _ => Err(DispatchError::Invalid),
        }
    }

    fn group_transfer(
        &mut self,
        payload: &[u8],
        request_id: [u8; 16],
    ) -> Result<(Zeroizing<Vec<u8>>, bool), DispatchError> {
        let command = transfer::decode_command(payload).map_err(|_| DispatchError::Invalid)?;
        let now = Instant::now();
        if self.transfer.as_ref().is_some_and(|t| t.expired(now)) {
            self.transfer = None;
        }
        match command {
            TransferCommand::Begin { len, digest } => {
                if self.transfer.is_some() {
                    return Err(DispatchError::Busy);
                }
                let (transfer, id) = Transfer::begin(request_id, len, digest, now)
                    .map_err(|_| DispatchError::Invalid)?;
                self.transfer = Some(transfer);
                Ok((transfer::enc_id(&id), false))
            }
            TransferCommand::Chunk { id, offset, bytes } => {
                let transfer = self.transfer.as_mut().ok_or(DispatchError::Invalid)?;
                let next = transfer
                    .append(id, offset, &bytes, now)
                    .map_err(|_| DispatchError::Invalid)?;
                Ok((transfer::enc_next(next), false))
            }
            TransferCommand::Execute { id } => {
                let mut transfer = self.transfer.take().ok_or(DispatchError::Invalid)?;
                let descriptor = transfer.execute_with(id, now, |input| {
                    match self.dispatch_operation(6, input, request_id) {
                        Ok((body, _)) => (0, body),
                        Err(error) => (dispatch_status(error), empty()),
                    }
                });
                self.transfer = Some(transfer);
                let (target_status, len, digest) =
                    descriptor.map_err(|_| DispatchError::Invalid)?;
                Ok((transfer::enc_descriptor(target_status, len, &digest), false))
            }
            TransferCommand::Read { id, offset, len } => {
                let transfer = self.transfer.as_mut().ok_or(DispatchError::Invalid)?;
                let bytes = transfer
                    .read(id, offset, len, now)
                    .map_err(|_| DispatchError::Invalid)?;
                Ok((transfer::enc_chunk(&bytes), false))
            }
            TransferCommand::Drop { id } => {
                if !self.transfer.as_ref().is_some_and(|t| t.drop_id(&id)) {
                    return Err(DispatchError::Invalid);
                }
                self.transfer = None;
                Ok((transfer::enc_empty(), false))
            }
        }
    }

    /// One step of filling the search index anew, which takes the words of deleted messages out of it: at the start, and
    /// once a day. Answers whether there is more to do. One that fails is done again after the next request.
    ///
    /// Not while the open could not clear what an older Bot stored: that is for want of room as a rule, and a refill writes
    /// the whole index of the old text again. The clearing empties the index itself.
    pub(crate) fn refill_search_step(&mut self, now: Instant) -> bool {
        if self.search_refill.is_some_and(|next| now < next) {
            return false;
        }
        let Some(core) = self.core.as_mut() else {
            return false;
        };
        if core.bot_stored_text_kept() {
            return false;
        }
        let step = core.refill_search_step();
        if let Ok(false) = step {
            self.search_refill = Some(now + SEARCH_REFILL);
        }
        step.unwrap_or(false)
    }

    pub(crate) fn expire_transfer(&mut self) {
        if self
            .transfer
            .as_ref()
            .is_some_and(|t| t.expired(Instant::now()))
        {
            self.transfer = None;
        }
    }

    pub(crate) fn transfer_timeout(&self) -> Option<std::time::Duration> {
        self.transfer
            .as_ref()
            .and_then(|t| t.time_left(Instant::now()))
    }

    #[cfg(test)]
    pub(crate) fn test_core(&mut self, core: ClientCore) {
        self.core = Some(core);
    }

    #[cfg(test)]
    pub(crate) fn test_transfer_deadline(&mut self, deadline: Instant) {
        let digest = [0; 32];
        let (mut transfer, _) = Transfer::begin([1; 16], 1, digest, Instant::now()).unwrap();
        transfer.test_expire_at(deadline);
        self.transfer = Some(transfer);
    }

    #[cfg(test)]
    pub(crate) fn test_completed_transfer_deadline(&mut self, deadline: Instant) {
        let now = Instant::now();
        let input = [0x81, 0x11];
        let digest: [u8; 32] = <sha2::Sha256 as sha2::Digest>::digest(input).into();
        let (mut transfer, id) = Transfer::begin([1; 16], input.len(), digest, now).unwrap();
        transfer.append(id, 0, &input, now).unwrap();
        transfer
            .execute_with(id, now, |_| (0, Zeroizing::new(vec![0x80])))
            .unwrap();
        transfer.test_expire_at(deadline);
        self.transfer = Some(transfer);
    }

    fn open(&mut self, payload: &[u8]) -> Result<Zeroizing<Vec<u8>>, DispatchError> {
        if self.core.is_some() {
            return Err(DispatchError::Invalid);
        }
        let (instance, community, installation, mut key) = decode_strict(payload, |d| {
            d.array(4)?;
            Ok((
                d.bytes_exact::<16>()?,
                d.bytes_exact::<16>()?,
                d.bytes_exact::<16>()?,
                Zeroizing::new(d.bytes_exact::<32>()?),
            ))
        })
        .map_err(|_| DispatchError::Invalid)?;
        if instance == [0; 16]
            || community == [0; 16]
            || installation == [0; 16]
            || key.iter().all(|b| *b == 0)
        {
            return Err(DispatchError::Invalid);
        }
        let store = Store::open(&self.state_dir, instance, community, installation, &key)
            .map_err(map_store)?;
        key.zeroize();
        let core = ClientCore::open_with_room(
            store.conn.clone(),
            &|| store.free_space(),
            &state::stored_excerpts,
        )
        .map_err(map_client)?;
        // Bot v2 Task 23: the v1 interaction groups (removed by the core as it opened) and the v1 state that went with
        // them, once.
        let mut store = store;
        for line in state::cleanup_v1(&mut store, core.interaction_groups_removed_at_open())
            .map_err(|_| DispatchError::Internal)?
        {
            eprintln!("{line}");
        }
        let identity = core.identity().map_err(map_client)?;
        let mut e = Encoder::new();
        e.array(2).uint(1).bytes(&identity);
        self.store = Some(store);
        self.core = Some(core);
        Ok(Zeroizing::new(e.into_vec()))
    }

    fn bootstrap(&mut self, payload: &[u8]) -> Result<(Zeroizing<Vec<u8>>, bool), DispatchError> {
        let (i, c, n, external_sender_key) = decode_strict(payload, |d| {
            d.array(4)?;
            Ok((
                d.bytes_exact::<16>()?,
                d.bytes_exact::<16>()?,
                d.bytes_exact::<16>()?,
                d.bytes_exact::<32>()?,
            ))
        })
        .map_err(|_| DispatchError::Invalid)?;
        let bind = self.store.as_ref().expect("opened").bind();
        if (i, c, n) != bind {
            return Err(DispatchError::Invalid);
        }
        let v = self
            .core
            .as_mut()
            .expect("opened")
            .bot_bootstrap_begin(&i, &c, &n, &external_sender_key)
            .map_err(map_client)?;
        Ok((Zeroizing::new(v), false))
    }
    fn complete(&mut self, payload: &[u8]) -> Result<(Zeroizing<Vec<u8>>, bool), DispatchError> {
        let (u, name, now) = decode_strict(payload, |d| {
            d.array(3)?;
            Ok((d.bytes_exact::<16>()?, d.text()?.to_owned(), d.uint()?))
        })
        .map_err(|_| DispatchError::Invalid)?;
        if name.is_empty() || name.len() > 256 {
            return Err(DispatchError::Invalid);
        }
        let v = self
            .core
            .as_mut()
            .expect("opened")
            .bot_bootstrap_complete(&u, &name, now)
            .map_err(map_client)?;
        Ok((Zeroizing::new(v), false))
    }
    fn session(&mut self, payload: &[u8]) -> Result<(Zeroizing<Vec<u8>>, bool), DispatchError> {
        let core = self.core.as_mut().expect("opened");
        let result = decode_strict(payload, |d| {
            let n = d.array_len()?;
            let sub = d.uint()?;
            let v = match (sub, n) {
                (0, 1) => core.identity().map(Some),
                (1, 3) => {
                    let nonce = d.bytes_exact::<32>()?;
                    let purpose = d.uint()?;
                    if purpose > 1 {
                        return Err(crate::store::cbor_shape());
                    }
                    core.session_sign(&nonce, purpose as u8).map(Some)
                }
                (2, 4) => {
                    let token = Zeroizing::new(d.text()?.to_owned());
                    let expires = d.uint()?;
                    let idle = d.uint()?;
                    core.session_store(&token, expires, idle).map(|_| None)
                }
                (3, 1) => core.session().map(Some),
                (4, 1) => core.session_clear().map(|_| None),
                (5, 1) => core.device_list_body().map(Some),
                (6, 1) => core.device_list_published().map(|_| None),
                // Whether text that an older Bot stored may be left in the store.
                (7, 1) => Ok(Some(
                    Encoder::new()
                        .uint(u64::from(core.bot_stored_text_kept()))
                        .as_slice()
                        .to_vec(),
                )),
                // The Bot's posts to a group, or to any, that have no answer from the server yet.
                (8, 2) => core
                    .bot_sends_waiting(d.opt_bytes_exact::<16>()?.as_ref())
                    .map(Some),
                _ => return Err(crate::store::cbor_shape()),
            };
            v.map_err(|_| crate::store::cbor_shape())
        })
        .map_err(|_| DispatchError::Invalid)?;
        Ok((
            result.map_or_else(empty, |v| Zeroizing::new(body(v))),
            false,
        ))
    }
    fn keypackage_intent(
        &mut self,
        payload: &[u8],
    ) -> Result<(Zeroizing<Vec<u8>>, bool), DispatchError> {
        let (instance, community, installation) = self.store.as_ref().expect("opened").bind();
        let result = self
            .core
            .as_mut()
            .expect("opened")
            .bot_keypackage_intent(&instance, &community, &installation, payload)
            .map_err(map_client)?;
        Ok((Zeroizing::new(result), false))
    }

    fn prepare_send(
        &mut self,
        payload: &[u8],
    ) -> Result<(Zeroizing<Vec<u8>>, bool), DispatchError> {
        let (operation, attempt, group, request, now, generation) = decode_prepare_send(payload)?;
        let result = self
            .core
            .as_mut()
            .expect("opened")
            .bot_send_prepare(&operation, &attempt, &group, &request, now, generation)
            .map_err(map_client)?;
        Ok((Zeroizing::new(result), false))
    }

    fn send_receipt(
        &mut self,
        payload: &[u8],
    ) -> Result<(Zeroizing<Vec<u8>>, bool), DispatchError> {
        let (operation, receipt) = decode_send_receipt(payload)?;
        self.core
            .as_mut()
            .expect("opened")
            .bot_send_receipt(&operation, &receipt)
            .map_err(map_client)?;
        Ok((empty(), false))
    }

    fn call_media_epoch(
        &mut self,
        payload: &[u8],
    ) -> Result<(Zeroizing<Vec<u8>>, bool), DispatchError> {
        let call = decode_call_epoch(payload)?;
        let result = self
            .core
            .as_ref()
            .expect("opened")
            .call_media_epoch(&call)
            .map_err(map_client)?;
        if result.is_empty() || result.len() > 262_144 {
            return Err(DispatchError::Unavailable);
        }
        Ok((Zeroizing::new(body(result)), false))
    }

    fn call_join_check(
        &mut self,
        payload: &[u8],
    ) -> Result<(Zeroizing<Vec<u8>>, bool), DispatchError> {
        let call = decode_call_epoch(payload)?;
        self.core
            .as_ref()
            .expect("opened")
            .call_join_check(&call)
            .map_err(map_client)?;
        Ok((empty(), false))
    }

    fn call_group_forget(
        &mut self,
        payload: &[u8],
    ) -> Result<(Zeroizing<Vec<u8>>, bool), DispatchError> {
        let call = decode_call_epoch(payload)?;
        self.core
            .as_mut()
            .expect("opened")
            .call_group_forget(&call)
            .map_err(map_client)?;
        Ok((empty(), false))
    }

    /// Helper op 27 `[group]` (Bot v2 Task 23, R1 d): forgets a text group of the Bot's community whose channel is not
    /// a Bot channel, or that the Bot was removed from. An unknown group is a no-op.
    fn group_forget(
        &mut self,
        payload: &[u8],
    ) -> Result<(Zeroizing<Vec<u8>>, bool), DispatchError> {
        let group = decode_call_epoch(payload)?;
        self.core
            .as_mut()
            .expect("opened")
            .bot_group_forget(&group)
            .map_err(map_client)?;
        Ok((empty(), false))
    }

    fn keypackage_resolve(
        &mut self,
        payload: &[u8],
    ) -> Result<(Zeroizing<Vec<u8>>, bool), DispatchError> {
        let (instance, community, installation) = self.store.as_ref().expect("opened").bind();
        self.core
            .as_mut()
            .expect("opened")
            .bot_keypackage_resolve(&instance, &community, &installation, payload)
            .map_err(map_client)?;
        Ok((empty(), false))
    }
    fn removal(&mut self, payload: &[u8]) -> Result<(Zeroizing<Vec<u8>>, bool), DispatchError> {
        let (r, g, seq, expires, now) = decode_strict(payload, |d| {
            d.array(5)?;
            Ok((
                d.bytes_exact::<16>()?,
                d.bytes_exact::<16>()?,
                d.uint()?,
                d.uint()?,
                d.uint()?,
            ))
        })
        .map_err(|_| DispatchError::Invalid)?;
        let v = self
            .core
            .as_mut()
            .expect("opened")
            .sign_removal(&r, &g, seq, expires, now)
            .map_err(map_client)?;
        Ok((Zeroizing::new(v), false))
    }
}

fn decode_request(input: &[u8]) -> Result<(MsgId, u64, Zeroizing<Vec<u8>>), ()> {
    if input.len() > HELPER_MAX {
        return Err(());
    }
    let (raw_id, operation, payload) = decode_strict(input, |d| {
        d.array(4)?;
        if d.uint()? != 1 {
            return Err(crate::store::cbor_shape());
        }
        let raw_id = d.bytes_exact::<16>()?;
        if raw_id == [0; 16] {
            return Err(crate::store::cbor_shape());
        }
        let operation = d.uint()?;
        let payload = d.bytes()?;
        if payload.is_empty() || payload.len() > HELPER_PAYLOAD_MAX {
            return Err(crate::store::cbor_shape());
        }
        decode_strict(payload, |body| {
            body.skip()?;
            Ok(())
        })
        .map_err(|_| crate::store::cbor_shape())?;
        Ok((raw_id, operation, Zeroizing::new(payload.to_vec())))
    })
    .map_err(|_| ())?;
    if (1..=16).contains(&operation) {
        let request = HelperRequest::decode(input).map_err(|_| ())?;
        Ok((
            request.request_id,
            request.operation,
            Zeroizing::new(request.payload),
        ))
    } else {
        Ok((MsgId::from_bytes(raw_id), operation, payload))
    }
}

type PreparedSend = ([u8; 16], [u8; 16], [u8; 16], Zeroizing<Vec<u8>>, u64, u64);

fn decode_prepare_send(payload: &[u8]) -> Result<PreparedSend, DispatchError> {
    let decoded = decode_strict(payload, |d| {
        d.array(6)?;
        Ok((
            d.bytes_exact::<16>()?,
            d.bytes_exact::<16>()?,
            d.bytes_exact::<16>()?,
            Zeroizing::new(d.bytes()?.to_vec()),
            d.uint()?,
            d.uint()?,
        ))
    })
    .map_err(|_| DispatchError::Invalid)?;
    if decoded.0 == [0; 16] || decoded.1 == [0; 16] || decoded.2 == [0; 16] || decoded.3.is_empty()
    {
        return Err(DispatchError::Invalid);
    }
    Ok(decoded)
}

fn decode_send_receipt(payload: &[u8]) -> Result<([u8; 16], Zeroizing<Vec<u8>>), DispatchError> {
    let decoded = decode_strict(payload, |d| {
        d.array(2)?;
        Ok((d.bytes_exact::<16>()?, Zeroizing::new(d.bytes()?.to_vec())))
    })
    .map_err(|_| DispatchError::Invalid)?;
    if decoded.0 == [0; 16] || decoded.1.is_empty() || decoded.1.len() > 512 {
        return Err(DispatchError::Invalid);
    }
    Ok(decoded)
}

fn decode_call_epoch(payload: &[u8]) -> Result<[u8; 16], DispatchError> {
    let call = decode_strict(payload, |d| {
        d.array(1)?;
        d.bytes_exact::<16>()
    })
    .map_err(|_| DispatchError::Invalid)?;
    if call == [0; 16] {
        return Err(DispatchError::Invalid);
    }
    Ok(call)
}

pub(crate) fn body(mut v: Vec<u8>) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(1).bytes(&v);
    v.zeroize();
    e.into_vec()
}
pub(crate) fn empty() -> Zeroizing<Vec<u8>> {
    let mut e = Encoder::new();
    e.array(0);
    Zeroizing::new(e.into_vec())
}
fn dispatch_status(error: DispatchError) -> u64 {
    match error {
        DispatchError::Invalid => 1,
        DispatchError::Forbidden => 2,
        DispatchError::Conflict => 4,
        DispatchError::Unavailable => 5,
        DispatchError::Busy => 6,
        DispatchError::NotFound => 7,
        DispatchError::Upgrade => 8,
        DispatchError::Internal => 9,
    }
}
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum DispatchError {
    Invalid,
    Forbidden,
    Conflict,
    Unavailable,
    Busy,
    NotFound,
    Upgrade,
    Internal,
}
impl From<StateError> for DispatchError {
    fn from(e: StateError) -> Self {
        match e {
            StateError::Invalid => Self::Invalid,
            StateError::Conflict => Self::Conflict,
            StateError::Internal => Self::Internal,
        }
    }
}
fn map_store(e: StoreError) -> DispatchError {
    match e {
        StoreError::Binding => DispatchError::Conflict,
        StoreError::Locked => DispatchError::Busy,
        StoreError::Version => DispatchError::Upgrade,
        StoreError::Database => DispatchError::Internal,
        _ => DispatchError::Invalid,
    }
}
pub(crate) fn map_client(e: dilla_core::client::ClientError) -> DispatchError {
    match e.code {
        "E_STORE_NEWER" => DispatchError::Upgrade,
        "E_CORE_STATE" => DispatchError::Conflict,
        "E_CORE_PENDING" => DispatchError::Busy,
        "E_CORE_INPUT" => DispatchError::Invalid,
        "E_CORE_NO_IDENTITY" => DispatchError::Unavailable,
        "E_CORE_NOT_FOUND" => DispatchError::NotFound,
        "E_BINDING"
        | "E_CREDENTIAL"
        | "E_DEVICE_LIST_STALE"
        | "E_DEVICE_REVOKED"
        | "E_DEVICE_UNLISTED"
        | "E_TIER_MISMATCH"
        | "E_UMK_CHANGED" => DispatchError::Forbidden,
        _ => DispatchError::Internal,
    }
}

#[cfg(test)]
mod send_abi_tests {
    use super::*;

    /// A send refused only while its group settles is busy (status 6, retry the same attempt); a durable-intent or
    /// scope refusal stays a conflict (status 4, final).
    #[test]
    fn a_pending_group_is_busy_and_a_state_refusal_is_a_conflict() {
        let error = |code| dilla_core::client::ClientError {
            code,
            detail: String::new(),
        };
        assert_eq!(map_client(error("E_CORE_PENDING")), DispatchError::Busy);
        assert_eq!(map_client(error("E_CORE_STATE")), DispatchError::Conflict);
        let revoked = map_client(error("E_DEVICE_REVOKED"));
        assert_eq!(revoked, DispatchError::Forbidden);
    }

    #[test]
    fn send_operations_require_exact_shapes_nonzero_ids_and_bounded_receipts() {
        let mut prepare = Encoder::new();
        prepare
            .array(6)
            .bytes(&[1; 16])
            .bytes(&[2; 16])
            .bytes(&[3; 16])
            .bytes(&[0x80])
            .uint(4)
            .uint(5);
        assert!(decode_prepare_send(&prepare.into_vec()).is_ok());

        let mut extra = Encoder::new();
        extra
            .array(7)
            .bytes(&[1; 16])
            .bytes(&[2; 16])
            .bytes(&[3; 16])
            .bytes(&[0x80])
            .uint(4)
            .uint(5)
            .null();
        assert!(matches!(
            decode_prepare_send(&extra.into_vec()),
            Err(DispatchError::Invalid)
        ));

        let mut zero_id = Encoder::new();
        zero_id
            .array(6)
            .bytes(&[0; 16])
            .bytes(&[2; 16])
            .bytes(&[3; 16])
            .bytes(&[0x80])
            .uint(4)
            .uint(5);
        assert!(matches!(
            decode_prepare_send(&zero_id.into_vec()),
            Err(DispatchError::Invalid)
        ));

        let mut receipt = Encoder::new();
        receipt.array(2).bytes(&[1; 16]).bytes(&[0x81]);
        assert!(decode_send_receipt(&receipt.into_vec()).is_ok());
        let mut oversized = Encoder::new();
        oversized.array(2).bytes(&[1; 16]).bytes(&vec![0; 513]);
        assert!(matches!(
            decode_send_receipt(&oversized.into_vec()),
            Err(DispatchError::Invalid)
        ));
    }

    /// The numbers of the removal feed's two operations stay taken and answer as any number the helper never had, with the
    /// payloads they took; the helper goes on.
    #[test]
    fn operations_17_and_18_are_unknown() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("dilla-helper-ops-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut helper = Helper::new(&dir);
        let mut ask = |operation: u64, payload: Encoder| {
            let mut request = Encoder::new();
            request
                .array(4)
                .uint(1)
                .bytes(&[operation as u8; 16])
                .uint(operation)
                .bytes(&payload.into_vec());
            let (status, answer, shutdown) = helper.dispatch(&request.into_vec()).unwrap();
            assert!(!shutdown);
            let answer = HelperResponse::decode(&answer).unwrap();
            assert_eq!(answer.status, status);
            (status, answer.payload)
        };
        let new = Encoder::new;
        let (instance, community, bot) = ([1; 16], [2; 16], [3; 16]);
        let group = [4; 16];

        let mut open = new();
        open.array(4).bytes(&instance).bytes(&community);
        open.bytes(&bot).bytes(&[5; 32]);
        assert_eq!(ask(1, open).0, 0);
        let mut begin = new();
        begin.array(4).bytes(&instance).bytes(&community);
        begin.bytes(&bot).bytes(&[6; 32]);
        assert_eq!(ask(2, begin).0, 0);
        let mut complete = new();
        complete.array(3).bytes(&[7; 16]).text("bot").uint(1);
        assert_eq!(ask(3, complete).0, 0);

        let proof = dilla_core::bot::RemovalProof {
            request_id: MsgId::from_bytes([8; 16]),
            actor_user: dilla_core::ids::UserId::from_bytes([9; 16]),
            actor_device: dilla_core::ids::DeviceId::from_bytes([10; 16]),
            community_id: dilla_core::ids::CommunityId::from_bytes(community),
            group_id: MsgId::from_bytes(group),
            target_seq: 1,
            expires: 1_800_000_030,
        }
        .encode()
        .unwrap();
        let mut feed_page = new();
        feed_page.array(2).bytes(&group).array(1).array(4);
        feed_page.uint(1).bytes(&proof).bytes(&[11; 64]);
        feed_page.uint(1_800_000_000);
        let mut empty_page = new();
        empty_page.array(2).bytes(&group).array(0);
        let mut actor = new();
        actor.array(4).bytes(&group).array(3).bytes(&proof);
        actor.bytes(&[11; 64]).uint(1_800_000_000).null().null();
        let mut unknown = new();
        unknown.array(0);
        let never_had = ask(1_000, unknown);
        assert_eq!(never_had.0, 1);
        for (operation, payload) in [(17, feed_page), (17, empty_page), (18, actor)] {
            assert_eq!(ask(operation, payload), never_had, "operation {operation}");
        }

        let mut identity = new();
        identity.array(1).uint(0);
        assert_eq!(ask(4, identity).0, 0, "the helper goes on");
        drop(helper);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn call_epoch_requires_exact_nonzero_call_id() {
        let mut valid = Encoder::new();
        valid.array(1).bytes(&[7; 16]);
        assert_eq!(decode_call_epoch(&valid.into_vec()).unwrap(), [7; 16]);

        for payload in [
            {
                let mut e = Encoder::new();
                e.array(1).bytes(&[0; 16]);
                e.into_vec()
            },
            {
                let mut e = Encoder::new();
                e.array(1).bytes(&[7; 15]);
                e.into_vec()
            },
            {
                let mut e = Encoder::new();
                e.array(2).bytes(&[7; 16]).uint(0);
                e.into_vec()
            },
        ] {
            assert!(matches!(
                decode_call_epoch(&payload),
                Err(DispatchError::Invalid)
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// The search index is filled anew at the start, and again a day later when a message went meanwhile.
    #[test]
    fn deleted_words_leave_the_index_at_the_start_and_once_a_day() {
        let conn = Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
        let mut helper = Helper::new(std::env::temp_dir());
        let start = Instant::now();
        helper.refill_search_step(start);
        helper.test_core(ClientCore::open(conn.clone()).unwrap());
        let delete = || {
            conn.lock()
                .unwrap()
                .execute_batch(
                    "INSERT INTO app_search_rows(group_id,seq,user_id,device_id,body,terms)
                       VALUES(zeroblob(16),1,zeroblob(16),zeroblob(16),'lantern',' lantern');
                     DELETE FROM app_search_rows;",
                )
                .unwrap();
        };
        let owed = || -> bool {
            conn.lock()
                .unwrap()
                .query_row(
                    "SELECT v<>x'00' FROM app_meta WHERE k='search_owed'",
                    [],
                    |r| r.get(0),
                )
                .unwrap()
        };
        delete();
        assert!(owed());
        helper.refill_search_step(start);
        assert!(!owed(), "at the start");
        delete();
        helper.refill_search_step(start + SEARCH_REFILL - Duration::from_secs(1));
        assert!(owed(), "once a day");
        helper.refill_search_step(start + SEARCH_REFILL);
        assert!(!owed());
    }

    /// A disk without room for the clearing of old text has none for a second index of it either.
    #[test]
    fn a_store_whose_old_text_is_kept_is_not_indexed_anew() {
        let conn = Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
        let mut core = ClientCore::open(conn.clone()).unwrap();
        core.bot_bootstrap_begin(&[1; 16], &[2; 16], &[3; 16], &[0x77; 32])
            .unwrap();
        core.bot_bootstrap_complete(&[4; 16], "store-bot", 1_800_000_000)
            .unwrap();
        drop(core);
        conn.lock()
            .unwrap()
            .execute_batch(
                "INSERT INTO app_search_rows(group_id,seq,user_id,device_id,body,terms)
                   VALUES(zeroblob(16),1,zeroblob(16),zeroblob(16),'lantern',' lantern'),
                         (zeroblob(16),2,zeroblob(16),zeroblob(16),'comet',' comet');
                 DELETE FROM app_search_rows WHERE seq=1;",
            )
            .unwrap();
        let start = |free: u64| {
            let mut helper = Helper::new(std::env::temp_dir());
            helper.test_core(
                ClientCore::open_with_room(conn.clone(), &|| free, &|_, _| Ok(false)).unwrap(),
            );
            let before = conn.lock().unwrap().total_changes();
            assert!(!helper.refill_search_step(Instant::now()));
            conn.lock().unwrap().total_changes() - before
        };
        assert_eq!(start(0), 0, "nothing is written");
        assert!(start(u64::MAX) > 0, "the clearing owes a refill");
    }
}
