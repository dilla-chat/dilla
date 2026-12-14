//! The soundboard's player (spec § 6, Receiving a play and Mixing): follows the client's sound events and plays each
//! sound into the call's own speaker mix through the media session ([`SoundCommand`]). Every client plays its own
//! cached copy of the end-to-end encrypted asset; nothing here is ever sent as call media.
//!
//! - A play of user `u` plays as source `sound:<u hex>` in the gain group `soundboard`, whose gain is the soundboard
//!   slider; a new play of the same user replaces it, a stop naming its current `play_id` clears it, and a moderator's
//!   stop of the user (this device's own user included) clears it at once.
//! - Nothing plays while this device is deafened, with the slider at 0 (the clip is then not even read), or when the
//!   sender is muted for me (their volume at 0 in Settings -> Voice).
//! - A sound playing when its catalog entry is dropped plays out: the player never looks at the catalog.
//! - Preview ([`Player::preview`]) plays to this device only, as `sound:preview`, under the same rules of deafen and
//!   volume; it sends no play.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use dilla_client::Client;
use dilla_client::features::soundboard::{AssetId, PlayId, SoundEvent};
use dilla_client::features::voice_prefs::values::VoiceValues;
use dilla_client::state::{AppState, UserId};
use tokio::sync::{broadcast, watch};

use crate::screens::voice::session::{MediaSession, SoundCommand, SoundSender};

/// The preview's source: one preview at a time, replaced by the next.
pub const PREVIEW_SOURCE: &str = "sound:preview";

/// The source a user's sounds play as.
pub fn source_of(user: UserId) -> String {
    format!("sound:{}", user.hex())
}

/// What the player reads of the app at an event: deafen, the slider and who is muted for me.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    /// This device is deafened (by itself or by a moderator).
    pub deafened: bool,
    /// The soundboard slider, 0 to 100.
    pub volume: u8,
    /// This device's own user.
    pub own_user: Option<UserId>,
    /// The per-person volumes (by user hex): a person at 0 is muted for me.
    pub volumes: dilla_client::features::voice_prefs::volume::Volumes,
}

impl View {
    pub fn of(s: &AppState, v: &VoiceValues) -> Self {
        let (_, server_deaf) = dilla_client::features::voice_moderation::own_locked(s);
        Self {
            deafened: s.voice.self_deaf || server_deaf,
            volume: s.soundboard.volume,
            own_user: s.account.user_id,
            volumes: v.volumes.clone(),
        }
    }

    /// Anything may play: not deafened and the slider above 0.
    fn audible(&self) -> bool {
        !self.deafened && self.volume > 0
    }

    fn muted_for_me(&self, user: UserId) -> bool {
        self.volumes.get(&user.hex()) == Some(&0)
    }

    fn gain(&self) -> f32 {
        f32::from(self.volume.min(100)) / 100.0
    }
}

/// The player's rules, apart from its plumbing: each event in, the commands for the media session out.
#[derive(Default)]
pub struct PlayerCore {
    /// The play each user's source plays now.
    playing: HashMap<UserId, PlayId>,
}

impl PlayerCore {
    /// What `event` asks of the call's mix, given the app as `view` says and the clip store as `clip` reads it (`clip` is
    /// only called for a sound that will play).
    pub fn on_event(
        &mut self,
        event: SoundEvent,
        view: &View,
        clip: &dyn Fn(AssetId) -> Option<Arc<[i16]>>,
    ) -> Vec<SoundCommand> {
        match event {
            SoundEvent::Play {
                user,
                asset,
                play_id,
                ..
            } => self.play(user, asset, play_id, !view.muted_for_me(user), view, clip),
            SoundEvent::Own { asset, play_id } => match view.own_user {
                Some(user) => self.play(user, asset, play_id, true, view, clip),
                None => Vec::new(),
            },
            SoundEvent::Stop { user, play_id } => {
                if self.playing.get(&user) == Some(&play_id) {
                    self.clear(user)
                } else {
                    Vec::new()
                }
            }
            SoundEvent::StopUser(user) => self.clear(user),
            SoundEvent::OwnStop => match view.own_user {
                Some(user) => self.clear(user),
                None => Vec::new(),
            },
        }
    }

    fn play(
        &mut self,
        user: UserId,
        asset: AssetId,
        play_id: PlayId,
        allowed: bool,
        view: &View,
        clip: &dyn Fn(AssetId) -> Option<Arc<[i16]>>,
    ) -> Vec<SoundCommand> {
        // A new play replaces this user's sound everywhere, also when this one plays nothing here.
        let mut out = self.clear(user);
        if !allowed || !view.audible() {
            return out;
        }
        let Some(samples) = clip(asset) else {
            return out;
        };
        self.playing.insert(user, play_id);
        out.push(SoundCommand::Gain(view.gain()));
        out.push(SoundCommand::Play {
            source: source_of(user),
            samples,
        });
        out
    }

    fn clear(&mut self, user: UserId) -> Vec<SoundCommand> {
        match self.playing.remove(&user) {
            Some(_) => vec![SoundCommand::Stop {
                source: source_of(user),
            }],
            None => Vec::new(),
        }
    }

    /// The preview of `samples`: on [`PREVIEW_SOURCE`], replacing the one playing; nothing while deafened or at volume 0.
    pub fn preview(view: &View, samples: Arc<[i16]>) -> Vec<SoundCommand> {
        if !view.audible() {
            return Vec::new();
        }
        vec![
            SoundCommand::Gain(view.gain()),
            SoundCommand::Play {
                source: PREVIEW_SOURCE.to_owned(),
                samples,
            },
        ]
    }

    /// The preview stops.
    pub fn stop_preview() -> Vec<SoundCommand> {
        vec![SoundCommand::Stop {
            source: PREVIEW_SOURCE.to_owned(),
        }]
    }

    /// The slider moved: every sound plays at its new gain.
    pub fn volume(view: &View) -> SoundCommand {
        SoundCommand::Gain(view.gain())
    }
}

/// The window's soundboard player: follows its client's sound events on the media session's runtime and drives the
/// session's sounds; [`Player::preview`] and [`Player::stop_preview`] for the picker and the add dialog. Dropping it
/// stops following.
pub struct Player {
    sounds: Option<SoundSender>,
    states: watch::Receiver<Arc<AppState>>,
    prefs: dilla_client::prefs::Prefs,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Player {
    /// Starts following `client`'s sound events into `session`'s call.
    pub fn start(client: &Client, session: &MediaSession) -> Player {
        let sounds = session.sound_sender();
        let states = client.state();
        let prefs = client.prefs();
        let task = sounds.clone().and_then(|out| {
            session.spawn(follow(
                client.sound_events(),
                states.clone(),
                prefs.clone(),
                client.soundboard(),
                out,
            ))
        });
        Player {
            sounds,
            states,
            prefs,
            task,
        }
    }

    fn view(&self) -> View {
        View::of(&self.states.borrow(), &VoiceValues::read(&self.prefs))
    }

    fn send(&self, commands: Vec<SoundCommand>) {
        if let Some(out) = &self.sounds {
            for c in commands {
                out.send(c);
            }
        }
    }

    /// Plays `samples` (48 kHz mono) to this device only, as [`PREVIEW_SOURCE`] in the `soundboard` group, replacing a
    /// preview already playing. Sends no play and needs no catalog entry. Nothing plays while deafened or at volume 0.
    pub fn preview(&self, samples: Arc<[i16]>) {
        self.send(PlayerCore::preview(&self.view(), samples));
    }

    /// Stops the preview.
    pub fn stop_preview(&self) {
        self.send(PlayerCore::stop_preview());
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

/// The player's loop: each sound event through [`PlayerCore`], and the slider's moves as gains.
async fn follow(
    mut events: broadcast::Receiver<SoundEvent>,
    mut states: watch::Receiver<Arc<AppState>>,
    prefs: dilla_client::prefs::Prefs,
    soundboard: dilla_client::features::soundboard::Soundboard,
    out: SoundSender,
) {
    let core = Mutex::new(PlayerCore::default());
    let mut volume = states.borrow().soundboard.volume;
    loop {
        tokio::select! {
            event = events.recv() => match event {
                Ok(event) => {
                    let view = View::of(&states.borrow(), &VoiceValues::read(&prefs));
                    let commands = core
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .on_event(event, &view, &|a| soundboard.clip(a));
                    for c in commands {
                        out.send(c);
                    }
                }
                // Missed events are missed sounds: a late one is worse than none.
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return,
            },
            changed = states.changed() => {
                if changed.is_err() {
                    return;
                }
                let now = states.borrow().soundboard.volume;
                if now != volume {
                    volume = now;
                    let view = View::of(&states.borrow(), &VoiceValues::read(&prefs));
                    out.send(PlayerCore::volume(&view));
                }
            }
        }
    }
}

// The recording sink is the `testing` feature's (this crate's own test build turns it on).
#[cfg(all(test, feature = "testing"))]
mod tests {
    use super::*;
    use crate::screens::voice::session::{SOUND_GROUP, SoundFeeder};
    use dilla_client::features::soundboard::PlayId;
    use dilla_client::state::{CommunityId, DeviceId};
    use dilla_media::playout::{PlayoutSink, Recorder, SinkCall};
    use std::cell::Cell;
    use std::time::Instant;

    const ALICE: UserId = UserId([0xa1; 16]);
    const ME: UserId = UserId([0xee; 16]);
    const TADA: AssetId = AssetId([7; 16]);

    fn view(volume: u8) -> View {
        View {
            deafened: false,
            volume,
            own_user: Some(ME),
            volumes: Default::default(),
        }
    }

    fn clip() -> Arc<[i16]> {
        Arc::from(vec![1000i16; 4_800])
    }

    fn play(user: UserId, id: u8) -> SoundEvent {
        SoundEvent::Play {
            community: CommunityId([1; 16]),
            user,
            device: DeviceId([2; 16]),
            asset: TADA,
            play_id: PlayId([id; 16]),
        }
    }

    /// The core's commands run on a feeder over a recording sink.
    struct Rig {
        core: PlayerCore,
        feeder: SoundFeeder,
        recorder: Recorder,
    }

    impl Rig {
        fn new() -> Self {
            let (sink, recorder) = PlayoutSink::recording();
            Self {
                core: PlayerCore::default(),
                feeder: SoundFeeder::new(sink),
                recorder,
            }
        }

        fn event(&mut self, e: SoundEvent, v: &View) {
            let commands = self.core.on_event(e, v, &|_| Some(clip()));
            self.run(commands);
        }

        fn run(&mut self, commands: Vec<SoundCommand>) {
            for c in commands {
                self.feeder.apply(c, Instant::now());
            }
        }

        /// The calls other than pushes.
        fn controls(&self) -> Vec<SinkCall> {
            self.recorder
                .calls()
                .into_iter()
                .filter(|c| !matches!(c, SinkCall::Push { .. }))
                .collect()
        }

        fn pushed(&self, source: &str) -> usize {
            self.recorder
                .calls()
                .iter()
                .filter_map(|c| match c {
                    SinkCall::Push { source: s, samples } if s == source => Some(*samples),
                    _ => None,
                })
                .sum()
        }
    }

    fn src(user: UserId) -> String {
        source_of(user)
    }

    #[test]
    fn mix_uses_soundboard_gain_group() {
        let mut rig = Rig::new();
        rig.event(play(ALICE, 1), &view(80));
        assert_eq!(
            rig.controls(),
            vec![
                SinkCall::Gain {
                    group: SOUND_GROUP.into(),
                    gain: 0.8
                },
                SinkCall::Group {
                    source: src(ALICE),
                    group: "soundboard".into()
                },
            ]
        );
        assert!(rig.pushed(&src(ALICE)) > 0);
        assert_eq!(src(ALICE), format!("sound:{}", "a1".repeat(16)));
    }

    #[test]
    fn preview_plays_on_the_preview_source_and_stop_preview_removes_it() {
        let mut rig = Rig::new();
        rig.run(PlayerCore::preview(&view(50), clip()));
        // A second preview replaces the first.
        rig.run(PlayerCore::preview(&view(50), clip()));
        rig.run(PlayerCore::stop_preview());
        assert_eq!(
            rig.controls(),
            vec![
                SinkCall::Gain {
                    group: "soundboard".into(),
                    gain: 0.5
                },
                SinkCall::Group {
                    source: PREVIEW_SOURCE.into(),
                    group: "soundboard".into()
                },
                SinkCall::Gain {
                    group: "soundboard".into(),
                    gain: 0.5
                },
                SinkCall::Remove(PREVIEW_SOURCE.into()),
                SinkCall::Group {
                    source: PREVIEW_SOURCE.into(),
                    group: "soundboard".into()
                },
                SinkCall::Remove(PREVIEW_SOURCE.into()),
            ]
        );
        assert!(rig.pushed(PREVIEW_SOURCE) > 0);
        assert!(rig.feeder.is_idle());
        // Deafened or at volume 0, a preview plays nothing.
        let deaf = View {
            deafened: true,
            ..view(100)
        };
        assert!(PlayerCore::preview(&deaf, clip()).is_empty());
        assert!(PlayerCore::preview(&view(0), clip()).is_empty());
    }

    #[test]
    fn same_user_play_replaces() {
        let mut rig = Rig::new();
        rig.event(play(ALICE, 1), &view(100));
        rig.event(play(ALICE, 2), &view(100));
        let removes: Vec<_> = rig
            .controls()
            .into_iter()
            .filter(|c| matches!(c, SinkCall::Remove(_)))
            .collect();
        assert_eq!(removes, vec![SinkCall::Remove(src(ALICE))]);
        assert_eq!(
            rig.feeder.playing().into_iter().collect::<Vec<_>>(),
            vec![src(ALICE)]
        );
        // The stop of the first play no longer matches.
        rig.event(
            SoundEvent::Stop {
                user: ALICE,
                play_id: PlayId([1; 16]),
            },
            &view(100),
        );
        assert!(!rig.feeder.is_idle());
    }

    #[test]
    fn stop_with_current_play_id_clears() {
        let mut rig = Rig::new();
        rig.event(play(ALICE, 1), &view(100));
        rig.event(
            SoundEvent::Stop {
                user: ALICE,
                play_id: PlayId([1; 16]),
            },
            &view(100),
        );
        assert!(rig.feeder.is_idle());
        assert_eq!(rig.controls().last(), Some(&SinkCall::Remove(src(ALICE))));
        // A moderator's stop of a user, this device's own included, clears it too.
        rig.event(play(ALICE, 3), &view(100));
        rig.event(SoundEvent::StopUser(ALICE), &view(100));
        assert!(rig.feeder.is_idle());
        rig.event(
            SoundEvent::Own {
                asset: TADA,
                play_id: PlayId([4; 16]),
            },
            &view(100),
        );
        assert_eq!(
            rig.feeder.playing().into_iter().collect::<Vec<_>>(),
            vec![src(ME)]
        );
        rig.event(SoundEvent::StopUser(ME), &view(100));
        assert!(rig.feeder.is_idle());
        rig.event(
            SoundEvent::Own {
                asset: TADA,
                play_id: PlayId([5; 16]),
            },
            &view(100),
        );
        rig.event(SoundEvent::OwnStop, &view(100));
        assert!(rig.feeder.is_idle());
    }

    #[test]
    fn stop_with_old_play_id_ignored() {
        let mut rig = Rig::new();
        rig.event(play(ALICE, 2), &view(100));
        let before = rig.controls();
        rig.event(
            SoundEvent::Stop {
                user: ALICE,
                play_id: PlayId([1; 16]),
            },
            &view(100),
        );
        rig.event(
            SoundEvent::Stop {
                user: ME,
                play_id: PlayId([2; 16]),
            },
            &view(100),
        );
        assert_eq!(rig.controls(), before);
        assert!(!rig.feeder.is_idle());
    }

    #[test]
    fn volume_zero_does_not_decode() {
        let reads = Cell::new(0);
        let mut core = PlayerCore::default();
        let commands = core.on_event(play(ALICE, 1), &view(0), &|_| {
            reads.set(reads.get() + 1);
            Some(clip())
        });
        assert!(commands.is_empty());
        assert_eq!(reads.get(), 0, "the clip is not even read at volume 0");
        let commands = core.on_event(play(ALICE, 2), &view(1), &|_| {
            reads.set(reads.get() + 1);
            Some(clip())
        });
        assert_eq!(reads.get(), 1);
        assert_eq!(commands.len(), 2);
    }

    #[test]
    fn deafened_plays_nothing() {
        let reads = Cell::new(0);
        let deaf = View {
            deafened: true,
            ..view(100)
        };
        let mut core = PlayerCore::default();
        for e in [
            play(ALICE, 1),
            SoundEvent::Own {
                asset: TADA,
                play_id: PlayId([2; 16]),
            },
        ] {
            assert!(
                core.on_event(e, &deaf, &|_| {
                    reads.set(reads.get() + 1);
                    Some(clip())
                })
                .is_empty()
            );
        }
        assert_eq!(reads.get(), 0);
    }

    #[test]
    fn muted_for_me_plays_nothing() {
        let mut muted = view(100);
        muted.volumes.insert(ALICE.hex(), 0);
        let mut rig = Rig::new();
        rig.event(play(ALICE, 1), &muted);
        assert!(rig.recorder.calls().is_empty());
        // A person at another volume still plays at the slider's gain only (per-person volume does not apply).
        let mut quieter = view(100);
        quieter.volumes.insert(ALICE.hex(), 30);
        rig.event(play(ALICE, 2), &quieter);
        assert_eq!(
            rig.controls().first(),
            Some(&SinkCall::Gain {
                group: "soundboard".into(),
                gain: 1.0
            })
        );
        // Muted while their sound plays: their next play replaces it with nothing.
        rig.event(play(ALICE, 3), &muted);
        assert!(rig.feeder.is_idle());
    }

    #[test]
    fn a_play_without_a_cached_clip_plays_nothing() {
        let mut core = PlayerCore::default();
        assert!(
            core.on_event(play(ALICE, 1), &view(100), &|_| None)
                .is_empty()
        );
    }
}
