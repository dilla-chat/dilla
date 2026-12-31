//! The running app of a person who signs in on a real host, for the live tests of several people.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use dilla_client::testing::host::{self as world, Host, Person};
use dilla_parity::Driver;
use dilla_parity::a11y::Tree;

pub const WAIT: Duration = Duration::from_secs(60);

/// The app of one person, on a data directory of its own.
pub struct App {
    pub app: Driver,
    /// After the app: a field goes once those before it are gone.
    _root: Folder,
    who: &'static str,
}

/// Deleted with what is in it, also when a test fails.
struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl App {
    /// Signs a new device of `person` in and opens #general.
    pub fn sign_in(host: &Host, person: &mut Person, who: &'static str) -> Self {
        let name = format!("target/live-{who}-{}", std::process::id());
        let root = world::repo_root().join(name);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let root = Folder(root);
        let mut app = Driver::launch(&root.0);
        app.wait_for("onboarding-signin", WAIT);
        app.click("onboarding-signin");
        app.wait_for("signin-server", WAIT);
        app.type_text("signin-server", &host.public);
        for field in [person.username.as_str(), world::PASSWORD] {
            app.press("tab");
            app.type_focused(field);
        }
        app.press("enter");
        app.wait_for("signin-code", WAIT);
        let code = person.next_code(host);
        app.type_text("signin-code", &code);
        app.click("signin-verify");
        app.wait_for("signin-key", WAIT);
        app.type_text("signin-key", &person.recovery_key);
        app.click("signin-add");
        app.wait_for("signin-open", WAIT);
        app.click("signin-open");
        app.wait_for("channel-general", WAIT);
        app.click("channel-general");
        app.wait_for("composer", WAIT);
        Self {
            app,
            _root: root,
            who,
        }
    }

    /// The screen, once `ready`. The session's clock moves on meanwhile, so what the app does by itself happens.
    pub fn until(&mut self, what: &str, ready: impl Fn(&Tree) -> bool) -> Tree {
        let deadline = Instant::now() + WAIT;
        loop {
            let tree = self.app.a11y_tree();
            if ready(&tree) {
                return tree;
            }
            assert!(
                Instant::now() < deadline,
                "{} waits for {what}: {:?}",
                self.who,
                tree.nodes
                    .iter()
                    .filter_map(|n| n.name())
                    .collect::<Vec<_>>()
            );
            std::thread::sleep(Duration::from_millis(200));
            self.app.advance(500);
        }
    }

    pub fn until_says(&mut self, words: &str) {
        self.until(words, |tree| says(tree, words));
    }

    /// Presses the control of this name, or the row that begins with it, once it is there.
    pub fn press(&mut self, name: &str) {
        self.until(name, |tree| control(tree, name).is_some());
        press(&mut self.app, name);
    }

    /// Keeps the frame for a look at it, when `DILLA_LIVE_SHOTS` names a directory. The focus stays where the app put it.
    pub fn keep(&mut self, name: &str) {
        self.app.wait_idle();
        if let Some(dir) = std::env::var_os("DILLA_LIVE_SHOTS") {
            let to = PathBuf::from(dir).join(format!("{name}.png"));
            self.app.screenshot().save(to).unwrap();
        }
    }
}

/// Where the control of this name is, or the row that begins with it.
fn control(tree: &Tree, name: &str) -> Option<[f64; 4]> {
    let row = format!("{name}, ");
    let is = |l: &str| l == name || l.starts_with(&row);
    let mut all = tree.nodes.iter();
    all.find(|n| n.interactive() && !n.disabled && n.name().is_some_and(is))
        .and_then(|n| n.bounds)
}

pub fn press(app: &mut Driver, name: &str) {
    let tree = app.a11y_tree();
    let [x, y, w, h] = control(&tree, name).unwrap_or_else(|| panic!("a control named {name}"));
    app.click_at((x + w / 2.0) as f32, (y + h / 2.0) as f32);
    app.wait_idle();
}

pub fn says(tree: &Tree, words: &str) -> bool {
    tree.nodes
        .iter()
        .filter_map(|n| n.name())
        .any(|l| l.contains(words))
}
