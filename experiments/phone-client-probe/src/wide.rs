//! What a first real phone app calls beside the six of the brief, so that the size counts it. Never run.

use std::path::Path;
use std::sync::Arc;

use dilla_client::Client;
use dilla_client::features::attachments::NewFile;
use dilla_client::features::profile::ProfilePatch;
use dilla_client::instances::Instances;
use dilla_client::signin::SignIn;
use dilla_client::state::{ChannelId, CommunityId, DeviceId, MessageId, UserId};
use zeroize::Zeroizing;

use crate::{KeyStore, Keys, PhoneClient, ProbeError, refused};

fn all(c: &Client, id: [u8; 16], text: String, bytes: Vec<u8>) -> usize {
    let (channel, msg, user) = (ChannelId(id), MessageId(id), UserId(id));
    drop(c.load_earlier(channel));
    drop(c.mark_unread(channel, 1));
    drop(c.threads().open(channel, msg));
    drop(c.threads().list(channel));
    drop(c.threads().reply(channel, msg, text.clone()));
    drop(c.threads().send_in_thread(channel, msg, text.clone()));
    drop(c.search().query(&text));
    drop(c.mentions().load());
    drop(c.dms().open_dm(user));
    drop(c.dms().open_group_dm(vec![user]));
    drop(c.dms().open(channel));
    drop(c.dms().send_text(channel, text.clone()));
    let m = c.messages();
    drop(m.edit(channel, msg, text.clone()));
    drop(m.delete(channel, msg));
    drop(m.pin(channel, msg, true));
    drop(m.retry(msg));
    drop(m.discard(msg));
    drop(m.load_pins(channel));
    m.typing(channel, true);
    drop(c.reactions().react(channel, msg, &text, true));
    drop(c.trust().safety_number(user, text.clone()));
    drop(c.trust().verify(user, text.clone()));
    drop(c.devices().refresh());
    drop(c.devices().rename(DeviceId(id), None));
    drop(c.devices().revoke(DeviceId(id), None));
    drop(
        c.devices()
            .sign_out_and_remove(Zeroizing::new(text.clone())),
    );
    drop(c.profile().load());
    drop(c.profile().update(ProfilePatch::default()));
    drop(
        c.members()
            .run(move |m| async move { m.open(CommunityId(id)).await }),
    );
    let a = c.attachments();
    let tray = a.tray(channel);
    drop(a.attach(&tray, vec![NewFile::from_bytes(&text, "image/png", bytes)]));
    drop(a.open(channel, 1, 0, true));
    drop(a.send(channel, text, tray.take_all().unwrap_or_default(), None));
    let s = c.state().borrow().clone();
    s.mentions.rows.len()
}

#[uniffi::export]
impl PhoneClient {
    pub fn wide(&self, id: Vec<u8>, text: String, bytes: Vec<u8>) -> Result<u64, ProbeError> {
        let id = id.try_into().map_err(|_| refused("E_INPUT"))?;
        Ok(self.with(|c| all(c, id, text, bytes))? as u64)
    }
}

/// A new device of an account, as the desktop signs it in.
#[uniffi::export]
pub fn wide_sign_in(
    root: String,
    server: String,
    keys: Arc<dyn KeyStore>,
    typed: Vec<String>,
) -> Result<(), ProbeError> {
    let [name, password, code, key] = &typed[..] else {
        return Err(refused("E_INPUT"));
    };
    let server = url::Url::parse(&server).map_err(|_| refused("E_INPUT"))?;
    let mut list = Instances::load(Path::new(&root)).map_err(|_| refused("E_LIST"))?;
    let cfg = list.add(server).map_err(|_| refused("E_LIST"))?;
    let mut s = SignIn::new(cfg, Arc::new(Keys(keys))).map_err(|e| refused(e.code()))?;
    let run = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| refused("E_RUNTIME"))?;
    run.block_on(async {
        s.instance_doc().await?;
        s.login(name, password).await?;
        s.code(code).await?;
        s.add_device(key).await
    })
    .map(drop)
    .map_err(|e| refused(e.code()))
}
