//! The phone engine against a real test host, through its own surface only, with the desktop's client on the other side.
//! Needs `dilla-testhost` and the WASI core (`DILLA_TESTHOST`, `DILLA_CORE_WASI`; see dilla-client's testing/host.rs), so it
//! runs only when asked: `cargo test --test live -- --ignored`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dilla_client::state::{ChannelId, UserId};
use dilla_client::testing::host::{PASSWORD, community, sign_up, start, start_host};
use phone_engine::{
    ConversationView, Engine, Enrolled, KeyStore, KeyStoreError, MessageView, Owed, Phase,
    PhoneClient, RowView,
};

/// The phone's key store, in memory.
#[derive(Default)]
struct Keys(Mutex<HashMap<String, Vec<u8>>>);

impl KeyStore for Keys {
    fn get(&self, account: String) -> Result<Option<Vec<u8>>, KeyStoreError> {
        Ok(self.0.lock().unwrap().get(&account).cloned())
    }
    fn set(&self, account: String, secret: Vec<u8>) -> Result<(), KeyStoreError> {
        self.0.lock().unwrap().insert(account, secret);
        Ok(())
    }
    fn delete(&self, account: String) -> Result<(), KeyStoreError> {
        self.0.lock().unwrap().remove(&account);
        Ok(())
    }
}

/// Waits, as a phone's loop does, until `holds` is true of the client.
fn until<T>(
    phone: &PhoneClient,
    what: &str,
    mut holds: impl FnMut(&PhoneClient) -> Option<T>,
) -> T {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(found) = holds(phone) {
            return found;
        }
        assert!(Instant::now() < end, "waited a minute for {what}");
        phone.next_change(500).expect("a running client");
    }
}

fn messages(view: &ConversationView) -> Vec<&MessageView> {
    view.rows
        .iter()
        .filter_map(|r| match r {
            RowView::Message { message } => Some(message),
            _ => None,
        })
        .collect()
}

fn texts(phone: &PhoneClient, conversation: &str) -> Vec<String> {
    let view = phone.conversation(conversation.to_owned(), 60).unwrap();
    view.map(|v| messages(&v).iter().map(|m| m.text.clone()).collect())
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dilla-testhost and the WASI core: see the top of this file"]
async fn a_phone_is_added_with_the_recovery_key_reads_writes_and_stays_signed_in() {
    let host = start_host("phone-engine-live", "127.0.0.1:0", None);
    let mut ada = sign_up(&host, &host.invites[0], "ada", "Ada", "phone-engine").await;
    let bo = sign_up(&host, &host.invites[0], "bob", "Bo", "phone-engine").await;
    community(&host, &ada, "Rota", &[&bo]);
    let bo_desk = start(&bo).await;
    let code = ada.next_code(&host);

    let root = tempdir("phone-engine-live");
    let keys = Arc::new(Keys::default());
    let public = host.public.clone();
    let (ada_name, ada_key, ada_user) =
        (ada.username.clone(), ada.recovery_key.clone(), ada.user_id);
    let (phone_root, phone_keys) = (root.clone(), keys.clone());
    // The engine blocks, as it does on a phone's own thread.
    let (engine, instance, phone) = tokio::task::spawn_blocking(move || {
        let engine = Engine::open(phone_root, phone_keys, true).unwrap();
        assert!(engine.instances().unwrap().is_empty());
        let flow = engine.sign_in(public).unwrap();
        assert_eq!(
            flow.login(ada_name.clone(), "wrong".into())
                .unwrap_err()
                .to_string(),
            "E_UNAUTHENTICATED"
        );
        assert_eq!(flow.login(ada_name, PASSWORD.into()).unwrap(), Owed::Code);
        flow.code(code).unwrap();
        assert_eq!(flow.add_device(ada_key).unwrap(), Enrolled::Ready);
        let instance = flow.instance_id();
        flow.end();
        let phone = engine.start(instance.clone()).unwrap();
        (engine, instance, phone)
    })
    .await
    .unwrap();

    // Home: the server and its channel, from the engine.
    let phone2 = phone.clone();
    let general = tokio::task::spawn_blocking(move || {
        let phone = phone2;
        until(&phone, "ready", |p| {
            (p.status().phase == Phase::Ready).then_some(())
        });
        let home = until(&phone, "the server", |p| {
            let home = p.home();
            (home.loaded && home.servers.iter().any(|s| s.name == "Rota")).then_some(home)
        });
        let server = home.servers.iter().find(|s| s.name == "Rota").unwrap();
        let general = server
            .channels
            .iter()
            .find(|c| c.name == "general")
            .expect("#general");
        phone.open(general.id.clone()).unwrap();
        general.id.clone()
    })
    .await
    .unwrap();

    // What others write comes in while the page is open; what the phone writes reaches them.
    let channel = ChannelId(phone_engine::id16(&general).unwrap());
    bo_desk.open_channel(channel).await.unwrap().unwrap();
    bo_desk
        .send_text(channel, "from bo".into())
        .await
        .unwrap()
        .unwrap();
    let phone2 = phone.clone();
    let general2 = general.clone();
    tokio::task::spawn_blocking(move || {
        until(&phone2, "bo's message", |p| {
            texts(p, &general2)
                .contains(&"from bo".to_owned())
                .then_some(())
        });
        let sent = phone2
            .send(general2.clone(), "from the phone".into(), None)
            .unwrap();
        assert_eq!(sent.len(), 32);
        let view = phone2.conversation(general2.clone(), 60).unwrap().unwrap();
        let own = messages(&view)
            .into_iter()
            .find(|m| m.text == "from the phone")
            .expect("its own row");
        assert!(own.own);
        assert_eq!(own.id.as_deref(), Some(sent.as_str()));
    })
    .await
    .unwrap();
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        let seen = bo_desk
            .state()
            .borrow()
            .timelines
            .get(&channel)
            .is_some_and(|t| {
                t.items
                    .iter()
                    .any(|i| i.body == "from the phone" && i.sender_user == Some(UserId(ada_user)))
            });
        if seen {
            break;
        }
        assert!(Instant::now() < end, "bo never saw the phone's message");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    // A direct message from bo is in the phone's list, and can be read and answered.
    bo_desk.dms().start();
    let dm = bo_desk
        .dms()
        .open_dm(UserId(ada_user))
        .await
        .unwrap()
        .unwrap();
    bo_desk
        .dms()
        .send_text(dm, "a word to you".into())
        .await
        .unwrap()
        .unwrap();
    let phone2 = phone.clone();
    tokio::task::spawn_blocking(move || {
        let row = until(&phone2, "the DM", |p| {
            let dms = p.dms();
            dms.rows
                .into_iter()
                .find(|r| r.id == dm.hex() && r.last.is_some())
        });
        assert!(!row.is_group);
        assert_eq!(row.people.first().map(|p| p.name.as_str()), Some("Bo"));
        phone2.open(row.id.clone()).unwrap();
        until(&phone2, "the DM's text", |p| {
            texts(p, &row.id)
                .contains(&"a word to you".to_owned())
                .then_some(())
        });
        phone2.send(row.id.clone(), "thanks".into(), None).unwrap();
        assert!(
            phone2
                .conversation(row.id.clone(), 0)
                .unwrap()
                .unwrap()
                .is_dm
        );
    })
    .await
    .unwrap();

    // Stopped and started again: no sign-in, the same account, the conversation still there.
    tokio::task::spawn_blocking(move || {
        phone.stop().unwrap();
        assert_eq!(
            phone.next_change(1_000).unwrap_err().to_string(),
            "E_STOPPED"
        );
        assert_eq!(
            phone.status().phase,
            Phase::Ready,
            "the last state stays readable"
        );
        assert_eq!(
            phone.open(general.clone()).unwrap_err().to_string(),
            "E_STOPPED"
        );
        drop(phone);
        assert_eq!(engine.instances().unwrap().len(), 1);
        let again = engine.start(instance).unwrap();
        until(&again, "ready again", |p| {
            (p.status().phase == Phase::Ready).then_some(())
        });
        assert_eq!(
            again.status().user_id.as_deref(),
            Some(UserId(ada_user).hex().as_str())
        );
        again.open(general.clone()).unwrap();
        until(&again, "the history", |p| {
            texts(p, &general)
                .contains(&"from bo".to_owned())
                .then_some(())
        });
        again.stop().unwrap();
    })
    .await
    .unwrap();
    drop(keys);
    std::fs::remove_dir_all(root).unwrap();
}

/// A new folder under the system's temporary one, as a path.
fn tempdir(tag: &str) -> String {
    let dir = std::env::temp_dir().join(format!("{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.to_str().unwrap().to_owned()
}
