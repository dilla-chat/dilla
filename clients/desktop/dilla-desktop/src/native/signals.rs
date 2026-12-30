//! Linux: SIGTERM, SIGINT and SIGHUP (a logout, `kill`, Ctrl+C, a closed terminal) quit the app as every other quit does,
//! without a question: the calls are left and what is typed is kept, with one bounded wait
//! ([`NativeShell::quit_now`]).
//!
//! Who does not want to wait sends another: a second SIGTERM or SIGINT ends the process at once, from a thread of its own,
//! so also when the interface hangs. A SIGHUP quits too but never counts, neither as the first nor as the second: at a
//! logout systemd sends it together with the SIGTERM. A signal that the app was started with as ignored (`nohup`, a
//! shell's `&`) stays ignored.

use std::future::poll_fn;
use std::task::Poll;

use gpui::App;
use tokio::signal::unix::{Signal, SignalKind, signal};

use super::NativeShell;

/// In the order they are looked at when more than one came.
const WATCHED: [libc::c_int; 3] = [libc::SIGHUP, libc::SIGTERM, libc::SIGINT];

/// Quits the app at the first signal.
pub fn install(cx: &mut App) {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let first = move || {
        let _ = tx.send(());
    };
    if let Err(e) = watch(first) {
        log::warn!("signals: not watched ({})", e.kind());
        return;
    }
    cx.spawn(async move |cx| {
        if rx.await.is_ok() {
            cx.update(|cx| {
                if !NativeShell::is_quitting(cx) {
                    NativeShell::quit_now(cx);
                }
            });
        }
    })
    .detach();
}

/// Calls `first` at the first signal, on the thread that then waits for the second. The signals are watched once this
/// returns.
#[allow(unsafe_code)] // One `_exit`; its SAFETY note is at the call.
fn watch(first: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .build()?;
    let mut signals = {
        let _in = runtime.enter();
        WATCHED
            .into_iter()
            .filter(|s| !ignored(*s))
            .map(|s| Ok((s, signal(SignalKind::from_raw(s))?)))
            .collect::<std::io::Result<Vec<_>>>()?
    };
    std::thread::Builder::new()
        .name("dilla-signals".into())
        .spawn(move || {
            runtime.block_on(async move {
                let (mut first, mut asked) = (Some(first), false);
                loop {
                    let signal = next(&mut signals).await;
                    if is_second(signal, &mut asked) {
                        // SAFETY: ends the process, and touches nothing of it. Not `exit`, whose handlers may wait.
                        unsafe { libc::_exit(128 + signal) }
                    }
                    if let Some(first) = first.take() {
                        first();
                    }
                }
            });
        })?;
    Ok(())
}

/// Whether `signal` is the person's second request to end. `asked`: there was one before. A SIGHUP is none.
fn is_second(signal: libc::c_int, asked: &mut bool) -> bool {
    signal != libc::SIGHUP && std::mem::replace(asked, true)
}

/// The next signal of `signals`.
async fn next(signals: &mut [(libc::c_int, Signal)]) -> libc::c_int {
    poll_fn(|cx| {
        let mut ready = signals
            .iter_mut()
            .filter_map(|(number, s)| s.poll_recv(cx).is_ready().then_some(*number));
        ready.next().map_or(Poll::Pending, Poll::Ready)
    })
    .await
}

/// The process ignores `signal` (proc_pid_status(5): `SigIgn`, a mask in hex).
fn ignored(signal: libc::c_int) -> bool {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let mask = status.lines().find_map(|l| l.strip_prefix("SigIgn:"));
    let mask = mask.and_then(|m| u64::from_str_radix(m.trim(), 16).ok());
    mask.is_some_and(|m| m >> (signal - 1) & 1 == 1)
}

#[cfg(test)]
#[allow(unsafe_code)] // The child's `signal` and the parent's `kill`; their SAFETY notes are at the calls.
mod tests {
    use std::io::{BufRead, BufReader, Lines, Write};
    use std::process::{Child, ChildStdout, Command, Stdio};
    use std::time::{Duration, Instant};

    use super::*;

    const CHILD: &str = "DILLA_TEST_SIGNALS_CHILD";

    /// The child, a process of its own: it never quits after the first signal, as an app that hangs.
    fn hangs() {
        // SAFETY: this process runs this test alone.
        unsafe {
            libc::signal(libc::SIGINT, libc::SIG_IGN);
            // Also when the tests themselves run under `nohup`.
            libc::signal(libc::SIGHUP, libc::SIG_DFL);
        }
        watch(|| println!("\ntold")).unwrap();
        assert!(ignored(libc::SIGINT), "as it was started");
        println!("\nwatched");
        // It answers for as long as it lives.
        for line in std::io::stdin().lines() {
            println!("\n{}", line.unwrap());
        }
    }

    /// `test` in a process of its own, once it watches its signals.
    struct Watching {
        child: Child,
        lines: Lines<BufReader<ChildStdout>>,
    }

    impl Watching {
        fn start(test: &str) -> Self {
            let name = format!("native::signals::tests::{test}");
            let mut child = Command::new(std::env::current_exe().expect("the test binary"))
                .args([&name, "--exact", "--nocapture", "--test-threads", "1"])
                .env(CHILD, "1")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .expect("the child runs");
            let lines = BufReader::new(child.stdout.take().unwrap()).lines();
            let mut this = Self { child, lines };
            assert!(this.says("watched"));
            this
        }

        fn says(&mut self, what: &str) -> bool {
            self.lines.any(|l| l.is_ok_and(|l| l == what))
        }

        fn send(&self, signal: libc::c_int) {
            let pid = libc::pid_t::try_from(self.child.id()).unwrap();
            // SAFETY: the child is not waited for yet, so the number is still its own.
            assert_eq!(unsafe { libc::kill(pid, signal) }, 0);
        }

        /// It still runs: it says back what it is told.
        fn lives(&mut self) -> bool {
            let told = writeln!(self.child.stdin.as_mut().unwrap(), "here");
            told.is_ok() && self.says("here")
        }

        /// It ends at a SIGTERM, sent until it does: one that comes before the last is read is one with it.
        fn ends_at_a_sigterm(mut self) {
            let until = Instant::now() + Duration::from_secs(30);
            while self.lives() {
                assert!(Instant::now() < until, "still there");
                self.send(libc::SIGTERM);
            }
            let ended = self.child.wait().unwrap();
            assert_eq!(ended.code(), Some(128 + libc::SIGTERM));
        }
    }

    #[test]
    fn the_first_signal_is_told_and_a_second_ends_at_once() {
        if std::env::var_os(CHILD).is_some() {
            return hangs();
        }
        let mut app = Watching::start("the_first_signal_is_told_and_a_second_ends_at_once");
        app.send(libc::SIGTERM);
        assert!(app.says("told"));
        app.send(libc::SIGHUP);
        app.ends_at_a_sigterm();
    }

    /// A logout sends both at once: that is one quit, whichever the app sees first. A second SIGTERM still ends it.
    #[test]
    fn a_sigterm_and_a_sighup_together_are_one_quit() {
        if std::env::var_os(CHILD).is_some() {
            return hangs();
        }
        for both in [[libc::SIGTERM, libc::SIGHUP], [libc::SIGHUP, libc::SIGTERM]] {
            let mut app = Watching::start("a_sigterm_and_a_sighup_together_are_one_quit");
            for signal in both {
                app.send(signal);
            }
            assert!(app.says("told"), "{both:?}");
            assert!(app.lives(), "{both:?}");
            app.ends_at_a_sigterm();
        }
    }

    /// The order the app reads them in, not the one they are sent in, decides: every one.
    #[test]
    fn only_a_second_sigterm_or_sigint_ends_at_once() {
        use libc::{SIGHUP, SIGINT, SIGTERM};
        for (signals, ends_at) in [
            (&[SIGHUP, SIGTERM][..], None),
            (&[SIGTERM, SIGHUP], None),
            (&[SIGHUP, SIGHUP, SIGHUP], None),
            (&[SIGHUP, SIGTERM, SIGTERM], Some(2)),
            (&[SIGTERM, SIGHUP, SIGTERM], Some(2)),
            (&[SIGINT, SIGTERM], Some(1)),
        ] {
            let mut asked = false;
            let ends = signals.iter().position(|s| is_second(*s, &mut asked));
            assert_eq!(ends, ends_at, "{signals:?}");
        }
    }
}
