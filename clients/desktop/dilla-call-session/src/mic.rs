//! The microphone's switches (what the person, the published state and a moderator say of it) and the follower that
//! applies them to one call's [`MuteSwitch`], moved out of dilla-desktop's `screens/voice/session.rs` so every client's
//! call runs the same driver (phone voice plan, section 2).

use std::sync::Arc;

use dilla_client::features::voice::{MediaLink, MicAsk};
use dilla_client::features::voice_prefs::values::{InputMode, VoiceValues};
use dilla_client::state::AppState;
use dilla_media::MuteSwitch;
use tokio::sync::watch;

use crate::link::{is_current, superseded};

/// session.ts `ownGate`: the microphone sends (not muted, deafened or with push to talk up) and the call is not paused.
pub fn own_gate(s: &AppState, ptt_mode: bool) -> bool {
    mic_open(s, ptt_mode) && !s.voice.call.paused()
}

/// The person's own switches as the published state has them.
fn published(s: &AppState) -> MicAsk {
    MicAsk {
        muted: s.voice.self_mute,
        deafened: s.voice.self_deaf,
        ptt_held: s.voice.ptt_held,
    }
}

/// The person's own switches as they count now, for the microphone and for what is drawn alike: each is closed when the
/// published state or what was last asked closes it, and open only when both are open. So a press that closes counts at
/// once, and one that opens counts when the state says so too. A deafened device is muted. A moderator's mute is not in it.
pub fn own_switches(s: &AppState, ask: MicAsk) -> MicAsk {
    let state = published(s);
    let deafened = state.deafened || ask.deafened;
    MicAsk {
        muted: state.muted || ask.muted || deafened,
        deafened,
        ptt_held: state.ptt_held && ask.ptt_held,
    }
}

/// What the call's microphone should be now, `(muted, deafened)`, from the state and the ask ([`own_switches`]) and the
/// settings as they are now (review I2: the mode is read on every change of the state, so a switch to push to talk
/// mid-call applies at once, as session.ts `setMode` does). A moderator's mute closes it whatever is asked. Where push to
/// talk does not apply (`ptt_allowed` false: a phone) a push-to-talk mode in the settings mutes nothing.
pub fn mic_want(
    prefs: &dilla_client::prefs::Prefs,
    s: &AppState,
    ask: MicAsk,
    ptt_allowed: bool,
) -> (bool, bool) {
    let ptt = ptt_allowed && VoiceValues::read(prefs).mode == InputMode::Ptt;
    let (_, server_deaf) = dilla_client::features::voice_moderation::own_locked(s);
    let own = own_switches(s, ask);
    (!opens(s, own, ptt), own.deafened || server_deaf)
}

/// What a call's microphone follows ([`follow_call`]): the client's state, the person's last ask, the settings, and the
/// platform's hold ([`crate::Platform`]), on a platform where push to talk applies or not.
pub struct MicInputs {
    pub states: watch::Receiver<Arc<AppState>>,
    pub asks: watch::Receiver<MicAsk>,
    pub prefs: dilla_client::prefs::Prefs,
    /// While true (another call or the audio session took the media) the microphone and the speaker are closed; the
    /// person's own switches are not touched, so their choice comes back with the release. Its sender gone, the last
    /// hold stands.
    pub hold: watch::Receiver<bool>,
    /// While true (the person did not allow the microphone: a listen-only join) the microphone is closed and the
    /// speaker plays; a change applies to a running call at once. Its sender gone, the last value stands.
    pub mic_off: watch::Receiver<bool>,
    pub ptt_allowed: bool,
}

/// Applies `(muted, deafened)` ([`mic_want`], or `(true, true)` while the platform holds the call) as it is now and on
/// every change of the state, the ask or the hold, and awaits nothing
/// else: nothing the call's loop or the client's publisher waits for can hold a mute back. Once no state can come any more
/// it applies `(true, true)` and returns; ended from outside (the call is over) or by a panic it applies the same as it
/// goes, also when it never ran. Nothing starts it again: a microphone whose follower is gone stays closed for the rest of its call. The ask's
/// sender says nothing of an end: it may outlive the client, and once it is gone the last ask stands.
pub(crate) fn follow_mute<F: FnMut((bool, bool))>(
    inputs: MicInputs,
    apply: F,
) -> impl std::future::Future<Output = ()> + use<F> {
    let MicInputs {
        mut states,
        mut asks,
        prefs,
        mut hold,
        mut mic_off,
        ptt_allowed,
    } = inputs;
    let mut apply = EndsClosed(apply);
    async move {
        let mut applied = None;
        let mut asking = true;
        let mut holding = true;
        let mut offing = true;
        loop {
            // The ask last: it is the newer of the two.
            let s = states.borrow_and_update().clone();
            let ask = *asks.borrow_and_update();
            let held = *hold.borrow_and_update();
            let off = *mic_off.borrow_and_update();
            let want = if held {
                (true, true)
            } else {
                let (muted, deafened) = mic_want(&prefs, &s, ask, ptt_allowed);
                (muted || off, deafened)
            };
            if applied != Some(want) {
                (apply.0)(want);
                applied = Some(want);
            }
            tokio::select! {
                r = states.changed() => if r.is_err() { return },
                r = asks.changed(), if asking => asking = r.is_ok(),
                r = hold.changed(), if holding => holding = r.is_ok(),
                r = mic_off.changed(), if offing => offing = r.is_ok(),
            }
        }
    }
}

/// [`follow_mute`]'s end, whichever way it comes: the last thing applied is `(true, true)`.
struct EndsClosed<F: FnMut((bool, bool))>(F);

impl<F: FnMut((bool, bool))> Drop for EndsClosed<F> {
    fn drop(&mut self) {
        // Also when a panic ended it. A second panic, here, may not leave this drop: it would end the process.
        let close = std::panic::AssertUnwindSafe(|| (self.0)((true, true)));
        let _ = std::panic::catch_unwind(close);
    }
}

/// `follow_mute` for one call's `switch`, until `link`'s join is over ([`superseded`]): a leave or a move closes the
/// switch at once, also while the call still joins. The call's loop ends on the same condition ([`until_over`](crate::until_over)), so a rejoin
/// of the same call gets a switch and a follower of its own.
pub fn follow_call(
    inputs: MicInputs,
    links: watch::Receiver<Option<Arc<MediaLink>>>,
    link: Arc<MediaLink>,
    switch: MuteSwitch,
) -> impl std::future::Future<Output = ()> {
    follow_call_then(inputs, links, link, switch, |_| {})
}

/// [`follow_call`] with `before` called ahead of each value it applies (a test's hook: a follower that panics there).
pub(crate) fn follow_call_then(
    inputs: MicInputs,
    links: watch::Receiver<Option<Arc<MediaLink>>>,
    link: Arc<MediaLink>,
    switch: MuteSwitch,
    mut before: impl FnMut((bool, bool)),
) -> impl std::future::Future<Output = ()> {
    let mut drive = drive(switch, links.clone(), link.clone());
    let mute = follow_mute(inputs, move |want| {
        before(want);
        drive(want);
    });
    async move {
        tokio::select! {
            biased;
            () = superseded(links, &link) => {}
            () = mute => {}
        }
    }
}

/// Runs a call's `follower` as a task of its own, ended when the set is dropped. It has run once when this returns: a task
/// that was only spawned waits until the caller does, and a join opens its devices first.
pub async fn follow_apart(
    follower: impl std::future::Future<Output = ()> + Send + 'static,
) -> tokio::task::JoinSet<()> {
    let mut set = tokio::task::JoinSet::new();
    set.spawn(follower);
    tokio::task::yield_now().await;
    set
}

/// What [`follow_call`] applies to: the call's own switch. The check here is for a leave or a move that lands after
/// [`follow_call`] looked at the link and before [`follow_mute`] reads the state, in one poll: that state has lost the call,
/// and with it a moderator's mute, and may not open the switch. (The client takes the link away before it publishes it.)
pub(crate) fn drive(
    switch: MuteSwitch,
    links: watch::Receiver<Option<Arc<MediaLink>>>,
    link: Arc<MediaLink>,
) -> impl FnMut((bool, bool)) {
    move |(muted, deafened)| {
        let over = !is_current(&links, &link);
        // The mute first: it is the one that may not wait.
        switch.set_muted(muted || over);
        switch.set_deafened(deafened || over);
    }
}

/// The microphone is open: not muted or deafened by this person or by a moderator (the call's community), and in
/// push-to-talk mode only while the key is held.
pub(crate) fn mic_open(s: &AppState, ptt_mode: bool) -> bool {
    opens(s, published(s), ptt_mode)
}

/// [`mic_open`] with the person's own switches as `own` has them.
fn opens(s: &AppState, own: MicAsk, ptt_mode: bool) -> bool {
    let (server_mute, _) = dilla_client::features::voice_moderation::own_locked(s);
    !(own.muted || own.deafened || server_mute) && (!ptt_mode || own.ptt_held)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{media_link, renewed};
    use std::time::Instant;

    /// The own device counts only while the mic sends (session.ts `ownGate`): never muted, deafened, paused, or with
    /// push to talk up. The session draws the own ring as `own ring && own_gate`.
    #[test]
    fn own_device_never_speaks_while_muted_deafened_paused_or_ptt_up() {
        let open = AppState::default();
        assert!(own_gate(&open, false));
        let mut muted = AppState::default();
        muted.voice.self_mute = true;
        let mut deafened = AppState::default();
        deafened.voice.self_deaf = true;
        let mut paused = AppState::default();
        paused.voice.call.phase = dilla_client::calls::CallPhase::In;
        paused.voice.call.error = Some("E_EPOCH_REFUSED".into());
        assert!(paused.voice.call.paused());
        let ptt_up = AppState::default();
        let mut ptt_held = AppState::default();
        ptt_held.voice.ptt_held = true;
        assert!(own_gate(&ptt_held, true));
        for (what, s, ptt) in [
            ("muted", &muted, false),
            ("deafened", &deafened, false),
            ("paused", &paused, false),
            ("push to talk up", &ptt_up, true),
        ] {
            assert!(!own_gate(s, ptt), "{what}");
        }
    }

    /// Review I2 (session.ts `setMode` applies live): what the call's mic does is read from the settings on every change
    /// of the state, so switching to push to talk mid-call mutes it at once (the switch publishes the voice values,
    /// which wakes the follower).
    #[test]
    fn a_mode_switch_mid_call_is_applied() {
        let dir = std::env::temp_dir().join(format!("dilla-i2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let prefs = dilla_client::prefs::Prefs::instance(&dir);
        let s = AppState::default();
        let ask = MicAsk::default();
        assert_eq!(
            mic_want(&prefs, &s, ask, true),
            (false, false),
            "voice activity: open"
        );
        prefs.set("voice.mode", &"ptt").unwrap();
        assert_eq!(
            mic_want(&prefs, &s, ask, true),
            (true, false),
            "push to talk, key up: muted"
        );
        // On a phone push to talk never applies: a synced push-to-talk mode does not mute it.
        assert_eq!(
            mic_want(&prefs, &s, ask, false),
            (false, false),
            "no push to talk here"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// [`follow_mute`] polled by hand, once after each change, so a test sees what every single change applied.
    struct Followed {
        states: watch::Sender<Arc<AppState>>,
        asks: watch::Sender<MicAsk>,
        prefs: dilla_client::prefs::Prefs,
        /// The platform's hold ([`crate::Platform`]): another call or the audio session took the media.
        hold: watch::Sender<bool>,
        /// The person did not allow the microphone ([`crate::Platform`]).
        mic_off: watch::Sender<bool>,
        ptt_allowed: bool,
        follower: std::pin::Pin<Box<dyn std::future::Future<Output = ()>>>,
        applied: std::sync::mpsc::Receiver<(bool, bool)>,
        dir: std::path::PathBuf,
    }

    impl Followed {
        /// In push-to-talk mode, the key held in the state and in the ask.
        fn start(tag: &str) -> Self {
            Self::applying(tag, |_| {})
        }

        /// As [`start`](Followed::start), where `apply` gets each value once it is recorded.
        fn applying(tag: &str, apply: impl FnMut((bool, bool)) + 'static) -> Self {
            Self::on(tag, true, apply)
        }

        /// As [`applying`](Followed::applying), on a platform where push to talk applies or (a phone) not.
        fn on(tag: &str, ptt_allowed: bool, mut apply: impl FnMut((bool, bool)) + 'static) -> Self {
            let dir =
                std::env::temp_dir().join(format!("dilla-follow-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let prefs = dilla_client::prefs::Prefs::instance(&dir);
            prefs.set("voice.mode", &"ptt").unwrap();
            let mut s = AppState::default();
            s.voice.ptt_held = true;
            s.voice.call.community = Some(COMMUNITY);
            s.account.user_id = Some(ME);
            let (states, rx) = watch::channel(Arc::new(s));
            let (asks, asked) = watch::channel(HELD);
            let (hold, held) = watch::channel(false);
            let (mic_off, off) = watch::channel(false);
            let (tx, applied) = std::sync::mpsc::channel();
            let inputs = MicInputs {
                states: rx,
                asks: asked,
                prefs: prefs.clone(),
                hold: held,
                mic_off: off,
                ptt_allowed,
            };
            let follower = Box::pin(follow_mute(inputs, move |want| {
                let _ = tx.send(want);
                apply(want);
            }));
            Self {
                states,
                asks,
                prefs,
                hold,
                mic_off,
                ptt_allowed,
                follower,
                applied,
                dir,
            }
        }

        /// Runs the follower until it waits again; whether it returned.
        fn poll(&mut self) -> bool {
            let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
            self.follower.as_mut().poll(&mut cx).is_ready()
        }

        /// One change of the state, and what the follower applied for it.
        fn change(&mut self, change: impl FnOnce(&mut AppState)) -> Vec<(bool, bool)> {
            self.states.send_modify(|s| change(Arc::make_mut(s)));
            assert!(!self.poll(), "it follows on");
            self.applied.try_iter().collect()
        }

        /// What a follower of its own (one call's, [`follow_call`]) is given: this one's state, ask, prefs and hold.
        fn inputs(&self) -> MicInputs {
            MicInputs {
                states: self.states.subscribe(),
                asks: self.asks.subscribe(),
                prefs: self.prefs.clone(),
                hold: self.hold.subscribe(),
                mic_off: self.mic_off.subscribe(),
                ptt_allowed: self.ptt_allowed,
            }
        }

        /// As [`change`](Followed::change), of the platform's hold alone.
        fn hold(&mut self, on: bool) -> Vec<(bool, bool)> {
            self.hold.send_replace(on);
            assert!(!self.poll(), "it follows on");
            self.applied.try_iter().collect()
        }

        /// As [`change`](Followed::change), of the ask alone.
        fn ask(&mut self, ask: MicAsk) -> Vec<(bool, bool)> {
            self.asks.send_replace(ask);
            assert!(!self.poll(), "it follows on");
            self.applied.try_iter().collect()
        }
    }

    impl Drop for Followed {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// Nothing asked closed, the push-to-talk key held.
    const HELD: MicAsk = MicAsk {
        muted: false,
        deafened: false,
        ptt_held: true,
    };
    const COMMUNITY: dilla_client::state::CommunityId = dilla_client::state::CommunityId([9; 16]);
    const ME: dilla_client::state::UserId = dilla_client::state::UserId([5; 16]);

    fn moderate(s: &mut AppState, bits: u8) {
        s.voice
            .moderation
            .insert(COMMUNITY, [(ME, bits)].into_iter().collect());
    }

    /// Every way a microphone closes reaches the call's switch with the change that made it, and so does the opening
    /// again.
    #[test]
    fn the_follower_applies_every_mute() {
        const OPEN: (bool, bool) = (false, false);
        let mut f = Followed::start("every");
        assert_eq!(f.change(|_| {}), vec![OPEN], "as it is at the start");
        assert_eq!(f.change(|s| s.voice.self_mute = true), vec![(true, false)]);
        assert_eq!(f.change(|s| s.voice.self_mute = false), vec![OPEN]);
        assert_eq!(f.change(|s| s.voice.self_deaf = true), vec![(true, true)]);
        assert_eq!(f.change(|s| s.voice.self_deaf = false), vec![OPEN]);
        assert_eq!(
            f.change(|s| s.voice.ptt_held = false),
            vec![(true, false)],
            "the key is let go"
        );
        assert_eq!(f.change(|s| s.voice.ptt_held = true), vec![OPEN]);
        assert_eq!(
            f.change(|s| moderate(s, 1)),
            vec![(true, false)],
            "muted by a moderator"
        );
        assert_eq!(
            f.change(|s| moderate(s, 2)),
            vec![(true, true)],
            "deafened by one"
        );
        assert_eq!(f.change(|s| moderate(s, 0)), vec![OPEN]);
        // The mode is read with each change (the switch in Settings publishes the voice values).
        f.prefs.set("voice.mode", &"vad").unwrap();
        assert_eq!(
            f.change(|s| s.voice.ptt_held = false),
            vec![],
            "no key needed"
        );
        f.prefs.set("voice.mode", &"ptt").unwrap();
        assert_eq!(
            f.change(|_| {}),
            vec![(true, false)],
            "back to push to talk"
        );
    }

    /// Review Focus 2: the person's own unmute never opens the microphone under a moderator's mute.
    #[test]
    fn a_local_unmute_does_not_open_a_moderators_mute() {
        let mut f = Followed::start("moderator");
        let mut applied = f.change(|s| {
            s.voice.self_mute = true;
            moderate(s, 1);
        });
        applied.extend(f.change(|s| s.voice.self_mute = false));
        applied.extend(f.change(|s| s.voice.self_deaf = true));
        assert_eq!(applied.last(), Some(&(true, true)), "the deafen is applied");
        assert!(applied.iter().all(|(muted, _)| *muted), "{applied:?}");
    }

    /// The published state is behind (the client's publisher is busy): each press that closes reaches the switch by the ask
    /// alone.
    #[test]
    fn an_ask_closes_the_microphone_before_the_state_says_so() {
        for (ask, want) in [
            (
                MicAsk {
                    muted: true,
                    ..HELD
                },
                (true, false),
            ),
            (
                MicAsk {
                    deafened: true,
                    ..HELD
                },
                (true, true),
            ),
            (
                MicAsk {
                    ptt_held: false,
                    ..HELD
                },
                (true, false),
            ),
        ] {
            let mut f = Followed::start("asked");
            assert_eq!(f.change(|_| {}), vec![(false, false)], "open");
            assert_eq!(f.ask(ask), vec![want], "{ask:?}");
        }
    }

    /// The ask only closes: an unmute opens nothing until the state says it too.
    #[test]
    fn an_unmute_waits_for_the_state() {
        let mut f = Followed::start("unmuted");
        f.ask(MicAsk {
            muted: true,
            ..HELD
        });
        f.change(|s| s.voice.self_mute = true);
        assert_eq!(f.ask(HELD), vec![], "the state is still muted");
        assert_eq!(
            f.change(|s| s.voice.self_mute = false),
            vec![(false, false)],
            "it opens with the state"
        );
        // A second press before the first is published: the state that opens comes while a mute is asked.
        f.change(|s| s.voice.self_mute = true);
        f.applied.try_iter().for_each(drop);
        assert_eq!(
            f.ask(MicAsk {
                muted: true,
                ..HELD
            }),
            vec![]
        );
        assert_eq!(f.change(|s| s.voice.self_mute = false), vec![]);
    }

    /// Review Focus 2, with the ask: whatever the person asks, a moderator's mute stays closed.
    #[test]
    fn an_ask_never_opens_a_moderators_mute() {
        let mut f = Followed::start("ask-moderator");
        let mut applied = f.change(|s| moderate(s, 1));
        applied.extend(f.ask(MicAsk {
            deafened: true,
            ..HELD
        }));
        applied.extend(f.ask(HELD));
        assert_eq!(applied.last(), Some(&(true, false)), "the ask is all open");
        assert!(applied.iter().all(|(muted, _)| *muted), "{applied:?}");
    }

    /// The ask's sender is kept apart from the client's end: gone, it ends nothing and the state is followed on; alive, it
    /// keeps nothing up once the states end.
    #[test]
    fn the_follower_ends_with_the_states_not_with_the_ask() {
        let mut f = Followed::start("ask-gone");
        f.change(|_| {});
        f.asks = watch::channel(HELD).0;
        assert!(!f.poll(), "the ask's sender is gone, the states are not");
        assert_eq!(f.change(|s| s.voice.self_mute = true), vec![(true, false)]);

        let mut f = Followed::start("ask-kept");
        f.change(|_| {});
        f.states = watch::channel(Arc::new(AppState::default())).0;
        assert!(f.poll(), "the states are gone, the ask's sender is not");
        assert_eq!(f.applied.try_iter().last(), Some((true, true)));
    }

    /// No state can come any more, so no mute can either: the microphone closes.
    #[test]
    fn the_follower_ends_closed() {
        let mut f = Followed::start("ends");
        assert_eq!(f.change(|_| {}), vec![(false, false)]);
        f.states = watch::channel(Arc::new(AppState::default())).0;
        assert!(f.poll(), "it returns once the states' sender is gone");
        assert_eq!(f.applied.try_iter().last(), Some((true, true)));
    }

    /// The call ends while the follower waits (its task is aborted): the microphone closes as well.
    #[test]
    fn a_follower_ended_with_its_call_ends_closed() {
        let mut f = Followed::start("aborted");
        assert_eq!(f.change(|_| {}), vec![(false, false)]);
        f.follower = Box::pin(std::future::pending());
        assert_eq!(f.applied.try_iter().last(), Some((true, true)));
    }

    /// A panic ends the follower and nothing starts it again: the microphone it had opened is closed, and stays closed.
    /// Also when closing it panics too.
    #[test]
    fn a_follower_that_panics_closes_the_microphone() {
        for again in [false, true] {
            let switch = MuteSwitch::new(true, true);
            let driven = switch.clone();
            let mut f = Followed::applying("panics", move |(muted, deafened)| {
                driven.set_muted(muted);
                driven.set_deafened(deafened);
                assert!(muted && !again, "a panic of the test's own");
            });
            // As a runtime runs a task: the panic is caught and the future dropped.
            let polled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.poll()));
            assert!(polled.is_err(), "it panicked");
            f.follower = Box::pin(std::future::pending());
            assert_eq!(
                f.applied.try_iter().collect::<Vec<_>>(),
                vec![(false, false), (true, true)],
                "opened, then closed; again: {again}"
            );
            assert!(switch.is_muted() && switch.is_deafened());
        }
    }

    /// Both halves of what the follower applies reach the call's switch.
    #[test]
    fn a_mute_and_a_deafen_both_reach_the_calls_switch() {
        let link = media_link([2; 16]);
        let (_links, rx) = watch::channel(Some(link.clone()));
        let switch = MuteSwitch::new(false, false);
        let mut f = Followed::applying("both", drive(switch.clone(), rx, link));
        let now = || (switch.is_muted(), switch.is_deafened());
        f.change(|s| s.voice.self_mute = true);
        assert_eq!(now(), (true, false));
        f.change(|s| s.voice.self_deaf = true);
        assert_eq!(now(), (true, true));
        f.change(|s| {
            s.voice.self_mute = false;
            s.voice.self_deaf = false;
        });
        assert_eq!(now(), (false, false));
    }

    /// Only a moderator muted this member. A leave or a move takes the call, and so that mute, out of the state while the
    /// old call still ends: the old call's switch never opens.
    #[test]
    fn a_call_that_was_left_never_opens_a_moderators_mute() {
        for next in [None, Some([4; 16])] {
            let link = media_link([2; 16]);
            let (links, rx) = watch::channel(Some(link.clone()));
            let switch = MuteSwitch::new(true, false);
            let mut f = Followed::applying("left", drive(switch.clone(), rx, link));
            f.change(|s| moderate(s, 1));
            assert!(switch.is_muted(), "muted by a moderator");
            // As the client does both: the link first, then the state.
            links.send_replace(next.map(media_link));
            let applied = f.change(|s| s.voice.call = Default::default());
            assert_eq!(applied, vec![(false, false)], "the state says open");
            assert!(switch.is_muted(), "left for {next:?}");
        }
    }

    /// A leave, a move, and a leave with a rejoin of the same call seen as one change: each closes the microphone of an
    /// unmuted person with no change of the state at all, and the follower is done: nothing opens that switch again.
    #[test]
    fn a_call_that_is_left_closes_an_open_microphone() {
        for next in [None, Some([4; 16]), Some([2; 16])] {
            let link = media_link([2; 16]);
            let (links, rx) = watch::channel(Some(link.clone()));
            let switch = MuteSwitch::new(false, false);
            let mut f = Followed::start("over");
            f.follower = Box::pin(follow_call(f.inputs(), rx, link, switch.clone()));
            assert!(!f.poll() && !switch.is_muted(), "open in the call");
            links.send_replace(next.map(media_link));
            assert!(f.poll(), "it ends with its call, left for {next:?}");
            assert!(switch.is_muted() && switch.is_deafened());
        }
    }

    /// Left before its follower ever ran, on a busy machine or while the join opens its devices: the switch closes all the
    /// same, whether the follower still gets a turn or is dropped with the join.
    #[test]
    fn a_call_left_before_its_follower_began_is_closed_too() {
        for runs in [true, false] {
            let link = media_link([2; 16]);
            let (links, rx) = watch::channel(Some(link.clone()));
            let switch = MuteSwitch::new(false, false);
            let mut f = Followed::start("unbegun");
            f.follower = Box::pin(follow_call(f.inputs(), rx, link, switch.clone()));
            links.send_replace(None);
            if runs {
                assert!(f.poll(), "it ends with its call");
            }
            f.follower = Box::pin(std::future::pending());
            assert!(switch.is_muted() && switch.is_deafened(), "ran: {runs}");
        }
    }

    /// The same call's link comes again (a new token): the microphone stays open, and is followed on.
    #[test]
    fn a_link_renewed_for_the_same_call_keeps_the_microphone_open() {
        let link = media_link([2; 16]);
        let (links, rx) = watch::channel(Some(link.clone()));
        let switch = MuteSwitch::new(false, false);
        let mut f = Followed::start("renewed");
        f.follower = Box::pin(follow_call(f.inputs(), rx, link.clone(), switch.clone()));
        assert!(!f.poll() && !switch.is_muted(), "open in the call");
        links.send_replace(Some(renewed(&link)));
        assert!(!f.poll() && !switch.is_muted(), "still open");
        f.change(|s| s.voice.self_mute = true);
        assert!(switch.is_muted(), "a mute still reaches it");
    }

    /// A mute pressed as the call starts, while the join opens its devices: it holds its worker without a wait, and what was
    /// only queued on that worker would not run before the join first waits.
    #[test]
    fn a_mute_pressed_as_the_call_starts_is_heard_before_the_joins_first_wait() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let link = media_link([2; 16]);
        let (_links, rx) = watch::channel(Some(link.clone()));
        let switch = MuteSwitch::new(false, false);
        let f = Followed::start("starts");
        let follower = follow_call(f.inputs(), rx, link, switch.clone());
        let (opening, opens) = std::sync::mpsc::channel();
        let (heard, hears) = std::sync::mpsc::channel::<()>();
        let join = rt.spawn(async move {
            let _follower = follow_apart(follower).await;
            let _ = opening.send(());
            // The devices open: no wait of the runtime's.
            let _ = hears.recv();
        });
        opens.recv().unwrap();
        // From the interface's thread.
        f.asks.send_replace(MicAsk {
            muted: true,
            ..HELD
        });
        let end = Instant::now() + std::time::Duration::from_secs(5);
        while !switch.is_muted() && Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let muted = switch.is_muted();
        drop(heard);
        rt.block_on(join).unwrap();
        assert!(muted, "heard while the devices open");
    }

    #[test]
    fn the_mic_is_open_only_unmuted_undeafened_and_while_ptt_is_held_in_ptt_mode() {
        let mut s = AppState::default();
        assert!(mic_open(&s, false));
        assert!(!mic_open(&s, true));
        s.voice.ptt_held = true;
        assert!(mic_open(&s, true));
        s.voice.self_deaf = true;
        assert!(!mic_open(&s, true));
        s.voice.self_deaf = false;
        s.voice.self_mute = true;
        assert!(!mic_open(&s, false));
    }

    /// Phone voice plan, section 1 ("Interrupted"): a platform hold (another call, the audio session lost) closes the
    /// microphone and the speaker at the media, and leaves the person's own switches as they were; released, what they
    /// chose comes back.
    #[test]
    fn a_hold_closes_the_media_and_its_release_gives_back_the_persons_switches() {
        let mut f = Followed::start("hold");
        assert_eq!(f.change(|_| {}), vec![(false, false)], "open");
        assert_eq!(f.hold(true), vec![(true, true)], "held: muted and deafened");
        let s = f.states.borrow().clone();
        assert!(
            !s.voice.self_mute && !s.voice.self_deaf,
            "the person's own switches are untouched"
        );
        assert_eq!(*f.asks.borrow(), HELD, "and so is what they asked");
        assert_eq!(
            f.change(|s| s.voice.self_mute = true),
            vec![],
            "a mute while held changes nothing yet"
        );
        assert_eq!(
            f.hold(false),
            vec![(true, false)],
            "released: their own mute, not the hold's deafen"
        );
        assert_eq!(
            f.change(|s| s.voice.self_mute = false),
            vec![(false, false)]
        );
    }

    /// Nothing the person does opens a held call: an unmute, a key press, a lifted deafen.
    #[test]
    fn nothing_opens_a_held_call() {
        let mut f = Followed::start("held-open");
        f.change(|s| s.voice.self_deaf = true);
        f.hold(true);
        let mut applied = f.change(|s| s.voice.self_deaf = false);
        applied.extend(f.ask(HELD));
        applied.extend(f.change(|s| s.voice.ptt_held = true));
        assert!(
            applied.iter().all(|want| *want == (true, true)),
            "{applied:?}"
        );
        assert_eq!(f.hold(false), vec![(false, false)]);
    }

    /// The hold's sender gone (the platform's end) leaves the last hold standing: a held call stays closed.
    #[test]
    fn a_hold_whose_sender_is_gone_stays() {
        let mut f = Followed::start("hold-gone");
        assert_eq!(f.change(|s| s.voice.self_mute = true), vec![(true, false)]);
        assert_eq!(f.hold(true), vec![(true, true)]);
        f.hold = watch::channel(false).0;
        assert!(!f.poll(), "the states still follow");
        assert_eq!(
            f.change(|s| s.voice.self_mute = false),
            vec![],
            "an unmute opens nothing: still held"
        );
        assert_eq!(f.applied.try_iter().last(), None);
    }

    /// A call's own follower ([`follow_call`]) obeys the hold too, at the call's switch.
    #[test]
    fn a_hold_reaches_the_calls_switch() {
        let link = media_link([2; 16]);
        let (_links, rx) = watch::channel(Some(link.clone()));
        let switch = MuteSwitch::new(false, false);
        let mut f = Followed::start("hold-switch");
        f.follower = Box::pin(follow_call(f.inputs(), rx, link, switch.clone()));
        assert!(!f.poll() && !switch.is_muted(), "open in the call");
        f.hold.send_replace(true);
        assert!(!f.poll());
        assert!(
            switch.is_muted() && switch.is_deafened(),
            "held at the media"
        );
        f.hold.send_replace(false);
        assert!(!f.poll());
        assert!(!switch.is_muted() && !switch.is_deafened(), "released");
    }

    /// On a phone (push to talk not allowed) a synced push-to-talk mode never mutes: the key is never held there.
    #[test]
    fn push_to_talk_never_mutes_where_it_does_not_apply() {
        let mut f = Followed::on("no-ptt", false, |_| {});
        assert_eq!(
            f.change(|s| s.voice.ptt_held = false),
            vec![(false, false)],
            "open, key up"
        );
        assert_eq!(
            f.change(|s| s.voice.self_mute = true),
            vec![(true, false)],
            "a mute still mutes"
        );
    }

    /// Review M3 of S2: where push to talk does not apply, a held key never opens a mute: a muted person whose state
    /// says the key is held stays muted, and so does one who asked for the mute.
    #[test]
    fn a_held_key_never_opens_a_mute_where_push_to_talk_does_not_apply() {
        let mut f = Followed::on("no-ptt-muted", false, |_| {});
        assert_eq!(f.change(|_| {}), vec![(false, false)], "open");
        assert_eq!(
            f.change(|s| {
                s.voice.self_mute = true;
                s.voice.ptt_held = true;
            }),
            vec![(true, false)],
            "muted, key held: still muted"
        );
        assert_eq!(
            f.ask(HELD),
            vec![],
            "an ask with the key held opens nothing"
        );
        let s = f.states.borrow().clone();
        let muted = MicAsk {
            muted: true,
            ..HELD
        };
        assert_eq!(mic_want(&f.prefs, &s, muted, false), (true, false));
    }

    /// Security review of E2 (3): listen-only is what the follower applies, not only what is shown. The microphone not
    /// allowed closes a running call's microphone at once (the speaker plays on), whatever the person's switches say;
    /// allowed again, their choice stands.
    #[test]
    fn a_microphone_not_allowed_closes_a_running_call_at_once() {
        let mut f = Followed::start("mic-off");
        assert_eq!(f.change(|_| {}), vec![(false, false)], "open");
        f.mic_off.send_replace(true);
        assert!(!f.poll(), "it follows on");
        assert_eq!(
            f.applied.try_iter().collect::<Vec<_>>(),
            vec![(true, false)],
            "closed, the speaker plays"
        );
        assert_eq!(f.ask(HELD), vec![], "no ask opens it");
        f.mic_off.send_replace(false);
        assert!(!f.poll());
        assert_eq!(
            f.applied.try_iter().collect::<Vec<_>>(),
            vec![(false, false)]
        );
    }
}
