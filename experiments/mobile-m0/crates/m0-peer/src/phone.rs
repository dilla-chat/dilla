//! The client under test, played by the desktop's library: it proves the check before a phone client exists. Its
//! operations are the ones every client under test has (scripts/check-b.mjs, the contract at the top).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dilla_client::keychain::MemoryKeychain;
use dilla_client::seams::{InstanceConfig, Keychain};
use dilla_client::signin::{Owed, SignIn, SignInError};
use dilla_client::testing::host::totp_code;
use serde_json::{Map, Value, json};

use crate::device::{Device, instance, online, start, stored_ledger};
use crate::{Answer, code, ledger, read_json, write_private};

pub struct Phone {
    secrets: Value,
    data: PathBuf,
    /// None until `sign_in` or `online`: a program started again reads its store and connects to nobody.
    device: Option<Device>,
}

impl Phone {
    pub fn new(secrets: &Path, data: &Path) -> Result<Self, String> {
        Ok(Self {
            secrets: read_json(secrets)?,
            data: data.to_path_buf(),
            device: None,
        })
    }

    pub async fn run(&mut self, op: &str, line: &Value) -> Answer {
        if op == "sign_in" {
            self.sign_in().await?;
            return Ok(json!({}));
        }
        if op == "online" {
            if let Some(device) = &self.device {
                device.client.reconnect();
                online(&device.client).await?;
            } else {
                self.connect().await?;
            }
            return Ok(json!({}));
        }
        let Some(device) = &self.device else {
            return match op {
                "ledger" => Ok(json!({ "entries": ledger::to_json(&self.stored().await?) })),
                _ => Err("E_NOT_ONLINE".to_owned()),
            };
        };
        match op {
            "servers" => {
                let state = device.client.state().borrow().clone();
                let channels = state.channels.iter().filter(|c| c.is_text()).count();
                Ok(json!({ "servers": state.communities.len(), "channels": channels }))
            }
            "send" => {
                let n = line["n"].as_u64().ok_or("E_BAD_LINE")?;
                device.send(n).await?;
                Ok(json!({}))
            }
            "offline" => {
                device.client.disconnect();
                Ok(json!({}))
            }
            "ledger" => Ok(json!({ "entries": ledger::to_json(&device.ledger().await?) })),
            _ => Err("E_BAD_LINE".to_owned()),
        }
    }

    /// Starts the client on the store it signed in with.
    async fn connect(&mut self) -> Result<(), String> {
        let (cfg, keys) = self.signed_in()?;
        self.device = Some(Device::open(start(cfg, keys).await?).await?);
        Ok(())
    }

    async fn stored(&self) -> Result<Vec<ledger::Entry>, String> {
        let (cfg, keys) = self.signed_in()?;
        tokio::task::spawn_blocking(move || stored_ledger(&cfg, keys.as_ref()))
            .await
            .map_err(|_| "E_PANICKED")?
    }

    fn signed_in(&self) -> Result<(InstanceConfig, Arc<dyn Keychain>), String> {
        let keys = self.load_keys()?.ok_or("E_NOT_SIGNED_IN")?;
        Ok((instance(&self.data, self.secret("server")?)?, keys))
    }

    async fn sign_in(&mut self) -> Result<(), String> {
        if self.device.is_some() || self.load_keys()?.is_some() {
            return Err("E_SIGNED_IN_ALREADY".to_owned());
        }
        let failed = |e: SignInError| code(&e.code());
        let keys = Arc::new(MemoryKeychain::new());
        let cfg = instance(&self.data, self.secret("server")?)?;
        let mut sign_in = SignIn::new(cfg, keys.clone()).map_err(failed)?;
        let owed = sign_in
            .login(self.secret("username")?, self.secret("password")?)
            .await
            .map_err(failed)?;
        if owed != Owed::Code {
            return Err("E_NO_CODE_ASKED".to_owned());
        }
        let last = self.secrets["totp_last"].as_u64().ok_or("E_BAD_SECRETS")?;
        let counter = next_counter(last).await;
        let totp = totp_code(self.secret("totp_secret")?, counter);
        sign_in.code(&totp).await.map_err(failed)?;
        sign_in
            .add_device(self.secret("recovery_key")?)
            .await
            .map_err(failed)?;
        drop(sign_in);
        self.save_keys(&keys)?;
        self.connect().await
    }

    fn secret(&self, name: &str) -> Result<&str, String> {
        self.secrets[name]
            .as_str()
            .ok_or_else(|| "E_BAD_SECRETS".to_owned())
    }

    // The store's key outlives a kill in a file of mode 0600 beside the store: a stand-in for a phone's keychain, for
    // throwaway accounts only.

    fn save_keys(&self, keys: &MemoryKeychain) -> Result<(), String> {
        let bytes = keys_to_json(keys).to_string();
        Ok(write_private(&self.data.join("keys.json"), bytes.as_bytes()).map_err(|_| "E_FILE")?)
    }

    fn load_keys(&self) -> Result<Option<Arc<dyn Keychain>>, String> {
        let file = self.data.join("keys.json");
        if !file.exists() {
            return Ok(None);
        }
        Ok(Some(Arc::new(keys_from(&read_json(&file)?)?)))
    }
}

/// Every secret of a keychain, for a private file.
pub(crate) fn keys_to_json(keys: &MemoryKeychain) -> Value {
    let mut all = Map::new();
    for account in keys.accounts() {
        if let Ok(Some(secret)) = keys.get(&account) {
            all.insert(account, json!(secret.to_vec()));
        }
    }
    Value::Object(all)
}

pub(crate) fn keys_from(all: &Value) -> Result<MemoryKeychain, String> {
    let keys = MemoryKeychain::new();
    for (account, secret) in all.as_object().ok_or("E_FILE")? {
        let secret: Vec<u8> = serde_json::from_value(secret.clone()).map_err(|_| "E_FILE")?;
        keys.set(account, &secret).map_err(|_| "E_FILE")?;
    }
    Ok(keys)
}

/// The next 30-second counter whose code the server takes: after `last`, and at most one ahead of the clock.
async fn next_counter(last: u64) -> u64 {
    loop {
        let since = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let now = since.as_secs() / 30;
        let want = now.saturating_sub(1).max(last + 1);
        if want <= now + 1 {
            return want;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}
