//! The one music player state the now-playing views read (`packages/web/src/screens/voice/music.tsx`, `musicView`): the
//! Bot's authenticated music snapshot for one voice channel, read while the Bot is in that channel's call. Nothing here
//! invents a value the snapshot does not carry: the requester is the member the Bot recorded, and the playhead runs on only
//! from the Bot's own stamp (Ruling AI; an older Bot's snapshot stays static).
//!
//! [`view_of`] is the pure part (tested); [`dock`] draws the compact row in the shell's dock slot from a [`MusicFeed`] the
//! shell provides, and [`music_card`] draws the card variant under the Bot's "started music" message.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use dilla_client::state::bot_admin::{MusicSnapshot, MusicState, MusicTrack, playhead_ms};
use dilla_client::state::{AppState, ChannelId, CommunityId, UserId};
use dilla_client::{Client, features::music::Music};
use dilla_desktop_ui::components::bot_admin::now_playing::{
    NowPlaying, NowPlayingLabels, NowPlayingVariant, PlayerTrack, QueueRow, up_next,
};
use dilla_desktop_ui::components::toast::show_error_toast_in;
use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, Window,
    div, px,
};

use crate::slots::{Extra, SlotCx};
use crate::strings::{t, tf};

/// What the dock needs to draw the player, which the shell's state loop keeps for its window ([`follow`]) whenever this
/// device is in a voice call with the Bot in it: the call's voice channel, its name, the Bot's name, the clock the
/// playhead runs on and the running client the controls call. The client is held weakly: a feed never keeps a released
/// client alive (final review M3).
#[derive(Clone)]
pub struct MusicFeed {
    pub state: Arc<AppState>,
    pub client: Option<std::rc::Weak<Client>>,
    pub community: CommunityId,
    /// The voice channel of this device's call.
    pub channel: ChannelId,
    /// The voice channel's name (the player's room).
    pub room: String,
    /// The Bot's name while it is in that call.
    pub bot: String,
    /// The device clock (unix ms) the playhead runs on: the shell's frozen clock in a fixture.
    pub now_ms: u64,
    /// The playhead runs on the device clock read at each draw (a running client's feed); `false` keeps it at
    /// [`Self::now_ms`] (a fixture's frozen clock).
    pub clock_runs: bool,
}

impl MusicFeed {
    /// The clock the playhead is drawn at now: the device clock for a running feed (as the card reads it, so the dock,
    /// the stage bar and the card agree), else the frozen one.
    pub fn draw_now_ms(&self) -> u64 {
        if self.clock_runs {
            device_now_ms()
        } else {
            self.now_ms
        }
    }
}

/// One window's player (final review C1: per window, as the voice area's state is): its feed and its track-end read.
#[derive(Default)]
struct WindowMusic {
    feed: Option<MusicFeed>,
    track_end: TrackEnd,
    /// The re-reads of the feed's player while it shows no track (`Client::follow_player`); they go with the feed.
    retry: Option<dilla_client::features::music::PlayerRetry>,
    /// The unavailable row's own paused flag (no snapshot says it): set by its toggle once the Bot took the pause or the
    /// resume, cleared when a snapshot arrives or the feed moves to another call.
    unavailable_paused: bool,
}

/// The feed `window`'s dock draws, if it has one.
pub fn feed(window: gpui::WindowId, cx: &App) -> Option<MusicFeed> {
    crate::per_window::get::<WindowMusic>(window, cx).and_then(|m| m.feed.clone())
}

/// The feed of this device's call (integration 3, step 5): `Some` while it is in a call (phase In) whose participants
/// include the community's pinned Bot user; the room is the call's channel name, the Bot its catalog name.
pub fn feed_of(
    state: &Arc<AppState>,
    client: Option<std::rc::Weak<Client>>,
    now_ms: u64,
) -> Option<MusicFeed> {
    let clock_runs = client.is_some();
    let call = &state.voice.call;
    if call.phase != dilla_client::calls::CallPhase::In {
        return None;
    }
    let channel = call.channel?;
    let room = state.channel(channel)?;
    let (community, bot_user) = bot_in_room(state, channel)?;
    Some(MusicFeed {
        state: state.clone(),
        client,
        community,
        channel,
        room: room.name.clone(),
        bot: member_name(state, community, bot_user),
        now_ms,
        clock_runs,
    })
}

/// The community and the pinned Bot user when that Bot is in the voice channel's call (the web's `botInRoom`: a participant
/// of the call is the catalog's `bot_user`).
fn bot_in_room(state: &AppState, channel: ChannelId) -> Option<(CommunityId, UserId)> {
    let community = state.channel(channel)?.community_id;
    let bot_user = state.bot.catalogs.get(&community)?.bot_user?;
    state
        .voice
        .calls
        .get(&channel)?
        .participants
        .iter()
        .any(|p| p.user_id == bot_user)
        .then_some((community, bot_user))
}

/// When the player is read again for the playing track's end: a second after it should end (music.tsx), `None` while
/// paused, without a track or without a length.
pub fn refresh_after_ms(snapshot: &MusicSnapshot, now_ms: u64) -> Option<u64> {
    let track = snapshot.track.as_ref()?;
    if snapshot.paused || track.duration_ms == 0 {
        return None;
    }
    Some(
        track
            .duration_ms
            .saturating_sub(playhead_ms(snapshot, now_ms))
            + 1_000,
    )
}

/// The track end's read, scheduled for one player's snapshot revision.
#[derive(Default)]
struct TrackEnd {
    key: Option<(ChannelId, u64)>,
    _timer: Option<gpui::Task<()>>,
}

#[cfg(test)]
thread_local! {
    /// A test's device clock (unix ms), when it sets one.
    static TEST_NOW_MS: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

fn device_now_ms() -> u64 {
    #[cfg(test)]
    if let Some(now) = TEST_NOW_MS.with(std::cell::Cell::get) {
        return now;
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The shell's state loop (integration 3, step 5), for its own window: keeps the dock's feed for `state` ([`feed_of`]),
/// reads the player when this window's call with the Bot starts (op 63 reads it again on the client), and again a second
/// after its track should end. Another window's loop never touches this window's feed (final review C1). Everything here
/// holds the client weakly: a release never waits for it.
pub fn follow(window: gpui::WindowId, state: &Arc<AppState>, client: &Rc<Client>, cx: &mut App) {
    let weak = Rc::downgrade(client);
    let mut read = |channel: ChannelId, cx: &mut App| {
        if let Some(client) = weak.upgrade() {
            drop(client.music().refresh(channel));
            crate::per_window::get_mut::<WindowMusic>(window, cx).retry =
                Some(client.follow_player(channel));
        }
    };
    follow_in(
        window,
        state,
        Some(Rc::downgrade(client)),
        device_now_ms(),
        &mut read,
        cx,
    );
}

/// A fixture's feed: the shell of a fixture has no client to run [`follow`], so the window's feed is what [`feed_of`] makes of
/// the fixture's call and the fixture's clock (a Bot's player in a joined call, drawn in the dock and on the stage).
#[cfg(feature = "automation")]
pub fn seed_fixture_feed(
    window: gpui::WindowId,
    state: &Arc<AppState>,
    clock: crate::screens::shell::Clock,
    cx: &mut App,
) {
    if let Some(feed) = feed_of(state, None, clock_ms(clock)) {
        crate::per_window::get_mut::<WindowMusic>(window, cx).feed = Some(feed);
    }
}

/// [`follow`] with the read it sends (`read`) and the clock it reads, so a test can count the reads.
fn follow_in(
    window: gpui::WindowId,
    state: &Arc<AppState>,
    client: Option<std::rc::Weak<Client>>,
    now_ms: u64,
    read: &mut dyn FnMut(ChannelId, &mut App),
    cx: &mut App,
) {
    let next = feed_of(state, client.clone(), now_ms);
    let before = feed(window, cx).map(|f| f.channel);
    let Some(channel) = next.as_ref().map(|f| f.channel) else {
        crate::per_window::set::<WindowMusic>(window, None, cx);
        return;
    };
    let snapshot_held = matches!(
        state.bot_admin.music.get(&channel),
        Some(MusicState::Available(_))
    );
    let music = crate::per_window::get_mut::<WindowMusic>(window, cx);
    music.feed = next;
    if before != Some(channel) || snapshot_held {
        music.unavailable_paused = false;
    }
    if before != Some(channel) {
        read(channel, cx);
    }
    let snapshot = match state.bot_admin.music.get(&channel) {
        Some(MusicState::Available(s)) => Some(s),
        _ => None,
    };
    let key = snapshot.map(|s| (channel, s.revision));
    if crate::per_window::get_mut::<WindowMusic>(window, cx)
        .track_end
        .key
        == key
    {
        return;
    }
    let timer = snapshot
        .and_then(|s| refresh_after_ms(s, now_ms))
        .and_then(|ms| client.clone().map(|weak| (ms, weak)))
        .map(|(ms, weak)| {
            cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(ms))
                    .await;
                if let Some(client) = weak.upgrade() {
                    drop(client.music().refresh(channel));
                }
            })
        });
    crate::per_window::get_mut::<WindowMusic>(window, cx).track_end =
        TrackEnd { key, _timer: timer };
}

/// The release path (integration 3, step 0 item 1): every window's feed of `client` goes, with its track-end read, and so
/// do the cards' reads.
pub fn release(client: &Rc<Client>, cx: &mut App) {
    crate::per_window::retain::<WindowCards>(cx, |_, c| {
        !c.client
            .as_ref()
            .is_some_and(|w| std::ptr::eq(w.as_ptr(), Rc::as_ptr(client)))
    });
    crate::per_window::retain::<WindowMusic>(cx, |_, m| {
        !m.feed
            .as_ref()
            .and_then(|f| f.client.as_ref())
            .is_some_and(|c| std::ptr::eq(c.as_ptr(), Rc::as_ptr(client)))
    });
}

/// `NowPlaying`'s props for one player, as `musicView` makes them.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerView {
    pub track: Option<PlayerTrack>,
    pub position_s: f64,
    pub playing: bool,
    pub meta: String,
    pub volume: Option<u8>,
    pub can_control: bool,
    pub blocked: String,
    pub queue: Vec<QueueRow>,
}

/// The member's name for a requester: the display name, else the username, else empty.
pub type NameOf<'a> = &'a dyn Fn(UserId) -> String;

/// `musicView`: the player of one channel. `state` is `None` while the Bot's snapshot is unavailable (it left, or the read
/// failed): the prototype's "{bot} left voice", and a press says the same.
pub fn view_of(
    state: Option<&MusicSnapshot>,
    room: &str,
    bot: &str,
    name_of: NameOf<'_>,
    in_call: bool,
    now_ms: u64,
) -> PlayerView {
    let Some(s) = state else {
        let left = tf("music.left", &[("bot", bot)]);
        return PlayerView {
            track: None,
            position_s: 0.0,
            playing: false,
            meta: left.clone(),
            volume: None,
            can_control: false,
            blocked: left,
            queue: Vec::new(),
        };
    };
    let requester = |track: &MusicTrack| track.requester.map(name_of).unwrap_or_default();
    let source = t("music.source.youtube");
    let current = s.track.as_ref();
    let meta = match current {
        None => tf("music.idleIn", &[("bot", bot), ("room", room)]),
        Some(track) if track.requester.is_none() => tf(
            "music.metaNoRequester",
            &[("source", source), ("room", room)],
        ),
        Some(track) => tf(
            "music.meta",
            &[
                ("source", source),
                ("name", &requester(track)),
                ("room", room),
            ],
        ),
    };
    let queue_row = |track: &MusicTrack, current: bool| QueueRow {
        title: track.title.clone().into(),
        by: requester(track).into(),
        duration_s: Some(track.duration_ms as f64 / 1000.0),
        current,
    };
    PlayerView {
        track: current.map(|track| PlayerTrack {
            title: track.title.clone().into(),
            duration_s: track.duration_ms as f64 / 1000.0,
        }),
        position_s: playhead_ms(s, now_ms) as f64 / 1000.0,
        playing: !s.paused,
        meta,
        volume: Some(s.volume),
        can_control: s.can_control,
        blocked: if in_call {
            t("music.blocked.dj").to_owned()
        } else {
            tf("music.blocked.join", &[("room", room)])
        },
        queue: current
            .map(|track| queue_row(track, true))
            .into_iter()
            .chain(s.queue.iter().map(|track| queue_row(track, false)))
            .collect(),
    }
}

/// The player's words, from the strings (`MUSIC_LABELS`); the queue toggle is filled with its count.
pub fn labels(up_next_count: usize) -> NowPlayingLabels {
    NowPlayingLabels {
        playing: t("music.playing").into(),
        paused: t("music.paused").into(),
        stopped: t("music.stopped").into(),
        idle: t("music.idle").into(),
        play: t("music.play").into(),
        pause: t("music.pause").into(),
        skip: t("music.skip").into(),
        stop: t("music.stop").into(),
        queue: tf("music.queue", &[("n", &up_next_count.to_string())]).into(),
        up_next: tf("music.upNext", &[("n", &up_next_count.to_string())]).into(),
    }
}

/// The member's name, as the web's `userName` finds it (the display name, else the username).
fn member_name(state: &AppState, community: CommunityId, user: UserId) -> String {
    state
        .members
        .get(&community)
        .and_then(|m| m.iter().find(|m| m.user_id == user))
        .map(|m| {
            if m.display.is_empty() {
                m.username.clone()
            } else {
                m.display.clone()
            }
        })
        .unwrap_or_default()
}

/// The controls of the player of `channel`: each runs the operation on the Bot and, when it is refused, says why in the
/// toast (`MusicPlayer`'s catch).
fn control(
    client: Option<std::rc::Weak<Client>>,
    channel: ChannelId,
    run: impl Fn(
        &Music,
        ChannelId,
        bool,
    ) -> tokio::sync::oneshot::Receiver<
        Result<(), dilla_client::features::music::MusicError>,
    > + 'static,
    paused_now: bool,
    bot: String,
) -> impl Fn(&mut Window, &mut App) + 'static {
    move |window: &mut Window, cx: &mut App| {
        let Some(client) = client.as_ref().and_then(std::rc::Weak::upgrade) else {
            return;
        };
        let rx = run(&client.music(), channel, paused_now);
        let bot = bot.clone();
        window
            .spawn(cx, async move |cx| {
                if let Ok(Err(error)) = rx.await {
                    // The code only, never an id, a title or the Bot's answer.
                    log::warn!("music: control refused: {}", error.code());
                    let text = toast_text(&error, &bot);
                    cx.update(|window, cx| {
                        show_error_toast_in(Some(window.window_handle().window_id()), text, cx)
                    })
                    .ok();
                }
            })
            .detach();
    }
}

/// The control a press asked for.
type PressedControl = Rc<dyn Fn(&mut Window, &mut App)>;

/// What a press does when the cached snapshot says you may not control the player.
#[derive(Debug, PartialEq, Eq)]
enum BlockedPress {
    /// The fresh snapshot lets you control it, and the control is still the right one: run it.
    Run,
    /// The fresh snapshot says no: say why.
    Refuse,
    /// The player could not be read again: say so, not that you may not.
    Unreadable,
    /// You may control it, but the player moved while it was read (paused or resumed): nothing runs; the card redraws
    /// with the fresh player and the next press is the right one.
    Changed,
}

/// Live bug 2026-12-04: a paused track schedules no re-read, so a `can_control: false` read earlier stayed and refused a DJ
/// locally, nothing sent. The player is read again first (`read`), and only the fresh snapshot (`fresh`, called once the
/// read answered) may refuse. `was_paused` is the paused flag of the snapshot the card was drawn from.
async fn re_read_before_refusing(
    read: tokio::sync::oneshot::Receiver<Result<(), dilla_client::features::music::MusicError>>,
    was_paused: Option<bool>,
    fresh: impl FnOnce() -> Option<MusicSnapshot>,
) -> BlockedPress {
    if !matches!(read.await, Ok(Ok(()))) {
        return BlockedPress::Unreadable;
    }
    match fresh() {
        Some(s) if !s.can_control => BlockedPress::Refuse,
        Some(s) if was_paused.is_some_and(|p| p != s.paused) => BlockedPress::Changed,
        Some(_) => BlockedPress::Run,
        None => BlockedPress::Unreadable,
    }
}

/// The player's `on_refused`: the press of a control the snapshot said no to. Reads the player again, then runs the
/// control, says `blocked`, or says the player could not be read.
fn refused_press(
    client: Option<std::rc::Weak<Client>>,
    channel: ChannelId,
    blocked: String,
    bot: String,
) -> impl Fn(Option<PressedControl>, &mut Window, &mut App) + 'static {
    move |run, window, cx| {
        let Some(held) = client.clone() else {
            show_error_toast_in(
                Some(window.window_handle().window_id()),
                blocked.clone(),
                cx,
            );
            return;
        };
        let Some(live) = held.upgrade() else { return };
        let was_paused = match live.state().borrow().bot_admin.music.get(&channel) {
            Some(MusicState::Available(s)) => Some(s.paused),
            _ => None,
        };
        let read = live.music().refresh(channel);
        drop(live);
        let (blocked, bot) = (blocked.clone(), bot.clone());
        window
            .spawn(cx, async move |cx| {
                let fresh = || {
                    let live = held.upgrade()?;
                    match live.state().borrow().bot_admin.music.get(&channel) {
                        Some(MusicState::Available(s)) => Some(s.clone()),
                        _ => None,
                    }
                };
                let outcome = re_read_before_refusing(read, was_paused, fresh).await;
                log::info!("music: a press the snapshot refused was re-read: {outcome:?}");
                cx.update(|window, cx| {
                    let shown_in = Some(window.window_handle().window_id());
                    match outcome {
                        BlockedPress::Run => {
                            if let Some(run) = &run {
                                run(window, cx);
                            }
                        }
                        BlockedPress::Refuse => show_error_toast_in(shown_in, blocked, cx),
                        BlockedPress::Unreadable => show_error_toast_in(
                            shown_in,
                            tf(
                                "music.error.operation-unavailable",
                                &[("bot", &bot_or_fallback(&bot))],
                            ),
                            cx,
                        ),
                        BlockedPress::Changed => window.refresh(),
                    }
                })
                .ok();
            })
            .detach();
    }
}

/// A refused control's toast (`MusicPlayer`'s catch), naming the community's Bot (`bot`; the fallback name while it is
/// not known).
fn toast_text(error: &dilla_client::features::music::MusicError, bot: &str) -> String {
    tf(error.toast_key(), &[("bot", &bot_or_fallback(bot))])
}

/// The Bot's name for copy: the feed's, else the fallback.
fn bot_or_fallback(bot: &str) -> String {
    if bot.is_empty() {
        t("serverSettings.bot.fallbackName").to_owned()
    } else {
        bot.to_owned()
    }
}

/// The dock row's neutral line while the Bot is in this device's call and its player could not be read
/// (`MusicState::Unavailable`, Jonas 2026-12-04); `None` otherwise (an idle Bot's player is read, not unavailable).
fn unavailable_line(feed: &MusicFeed) -> Option<String> {
    matches!(
        feed.state.bot_admin.music.get(&feed.channel),
        Some(MusicState::Unavailable)
    )
    .then(|| tf("music.unavailable", &[("bot", &bot_or_fallback(&feed.bot))]))
}

#[cfg(test)]
fn dock_element_of(feed: &MusicFeed) -> Option<AnyElement> {
    element(
        feed,
        NowPlayingVariant::Compact,
        "now-playing",
        false,
        None,
        false,
    )
    .map(IntoElement::into_any_element)
}

/// The unavailable row's toggle with its own paused flag `paused`: what it shows (playing: the pause button) and the
/// `pause` it sends (`Music::pause(channel, paused)`): playing sends a pause, paused a resume.
fn unavailable_toggle(paused: bool) -> (bool, bool) {
    (!paused, !paused)
}

/// Whether the unavailable row of `window` shows its music paused.
fn unavailable_paused(window: gpui::WindowId, cx: &App) -> bool {
    crate::per_window::get::<WindowMusic>(window, cx).is_some_and(|m| m.unavailable_paused)
}

/// The Bot took the unavailable row's pause (`paused`) or resume, in `window`'s call of `channel`.
fn set_unavailable_paused(window: gpui::WindowId, channel: ChannelId, paused: bool, cx: &mut App) {
    if feed(window, cx).is_some_and(|f| f.channel == channel) {
        crate::per_window::get_mut::<WindowMusic>(window, cx).unavailable_paused = paused;
    }
}

/// The compact row while the player cannot be read: the neutral line, the Bot, and play/pause and skip, which still reach
/// the Bot (the playing state is not known: the toggle offers pause, as the Bot is in the call to play). A refused control
/// says why in the toast, as ever.
fn unavailable_row(feed: &MusicFeed, id: &'static str, paused: bool) -> NowPlaying {
    let line = unavailable_line(feed).unwrap_or_default();
    let (playing, send) = unavailable_toggle(paused);
    let (client, channel, bot) = (feed.client.clone(), feed.channel, feed.bot.clone());
    let toggle = move |window: &mut Window, cx: &mut App| {
        let Some(client) = client.as_ref().and_then(std::rc::Weak::upgrade) else {
            return;
        };
        let rx = client.music().pause(channel, send, None);
        let (bot, id) = (bot.clone(), window.window_handle().window_id());
        window
            .spawn(cx, async move |cx| match rx.await {
                Ok(Ok(())) => {
                    cx.update(|window, cx| {
                        set_unavailable_paused(id, channel, send, cx);
                        window.refresh();
                    })
                    .ok();
                }
                Ok(Err(error)) => {
                    log::warn!("music: control refused: {}", error.code());
                    let text = toast_text(&error, &bot);
                    cx.update(|window, cx| {
                        show_error_toast_in(Some(window.window_handle().window_id()), text, cx)
                    })
                    .ok();
                }
                Err(_) => {}
            })
            .detach();
    };
    NowPlaying::new(id, NowPlayingVariant::Compact, labels(0))
        .unavailable(line)
        .playing(playing)
        .bot(feed.bot.clone())
        .can_control(true, t("music.blocked.dj"))
        .on_toggle(toggle)
        .on_skip(control(
            feed.client.clone(),
            feed.channel,
            |m, ch, _| m.skip(ch, None),
            false,
            feed.bot.clone(),
        ))
}

/// What the card calls when its queue toggle is pressed: whether the queue should now be open.
type QueueToggle = Rc<dyn Fn(bool, &mut Window, &mut App)>;

fn element(
    feed: &MusicFeed,
    variant: NowPlayingVariant,
    id: &'static str,
    queue_open: bool,
    on_queue: Option<QueueToggle>,
    unavailable_paused: bool,
) -> Option<NowPlaying> {
    let snapshot = match feed.state.bot_admin.music.get(&feed.channel)? {
        MusicState::Available(s) => s,
        MusicState::Unavailable if variant == NowPlayingVariant::Compact => {
            return Some(unavailable_row(feed, id, unavailable_paused));
        }
        MusicState::Unavailable => return None,
    };
    let name_of = |user: UserId| member_name(&feed.state, feed.community, user);
    let view = view_of(
        Some(snapshot),
        &feed.room,
        &feed.bot,
        &name_of,
        true,
        feed.draw_now_ms(),
    );
    let paused = !view.playing;
    let mut player = NowPlaying::new(id, variant, labels(up_next(&view.queue)))
        .track(view.track.clone())
        .position(view.position_s)
        .playing(view.playing)
        .meta(view.meta.clone())
        .bot(feed.bot.clone())
        .can_control(view.can_control, view.blocked.clone())
        .on_refused(refused_press(
            feed.client.clone(),
            feed.channel,
            view.blocked.clone(),
            feed.bot.clone(),
        ))
        .queue(view.queue.clone(), queue_open)
        .on_toggle(control(
            feed.client.clone(),
            feed.channel,
            |m, ch, paused| m.pause(ch, !paused, None),
            paused,
            feed.bot.clone(),
        ))
        .on_skip(control(
            feed.client.clone(),
            feed.channel,
            |m, ch, _| m.skip(ch, None),
            paused,
            feed.bot.clone(),
        ))
        .on_stop(control(
            feed.client.clone(),
            feed.channel,
            |m, ch, _| m.stop(ch, None),
            paused,
            feed.bot.clone(),
        ));
    if let Some(volume) = view.volume {
        player = player.volume(tf("music.volume", &[("n", &volume.to_string())]));
    }
    if let Some(on_queue) = on_queue {
        player = player.on_queue_toggle(move |open, window, cx| on_queue(open, window, cx));
    }
    Some(player)
}

/// The compact row inside the voice dock's card (`slots::dock`, prototype line 178: after the call's row, under its own
/// 1px `--ok-divider` rule with the card's 8px gap above it): `None` without a call, without the Bot in it, or with it
/// in the call and no track (`music.idleIn`: nothing to draw, so the panel has no section, and a track that ends takes
/// it away). The dock asks for it only while it is drawn, so on the call's own stage the stage bar ([`stage_bar`]) is
/// the one player.
pub fn compact_in_dock(row: (f32, f32), window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let feed = feed(window.window_handle().window_id(), cx)?;
    playhead_tick(
        feed.clock_runs && playhead_runs(feed.state.bot_admin.music.get(&feed.channel)),
        window,
        cx,
    );
    // An idle Bot (an available snapshot with no track) has nothing to draw: no section, so no empty band under the panel.
    if matches!(
        feed.state.bot_admin.music.get(&feed.channel),
        Some(MusicState::Available(s)) if s.track.is_none()
    ) {
        return None;
    }
    let paused = unavailable_paused(window.window_handle().window_id(), cx);
    element(
        &feed,
        NowPlayingVariant::Compact,
        "now-playing",
        false,
        None,
        paused,
    )
    .map(|player| player.row_motion(row.0, row.1).into_any_element())
}

/// Whether the stage of `channel` draws the now-playing bar (VoiceView.tsx:614 `joined && !dm && v.music?.track !== undefined`):
/// the feed is the one of this device's call (phase In, the Bot in it) and it is this stage's own channel, and a track plays.
/// A DM is not a voice channel, so it never has a feed.
pub fn stage_shows(feed: Option<&MusicFeed>, channel: ChannelId, has_track: bool) -> bool {
    has_track && feed.is_some_and(|f| f.channel == channel)
}

/// The bar on top of the voice stage of `channel` (CallStage.tsx:239-241: first in the stage body, `--d-stage-gap` above the
/// tiles), drawn from the dock's own feed and so from the dock's own read and watch: it starts none of its own, and it goes
/// with the call. `None` unless [`stage_shows`].
pub fn stage_bar(channel: ChannelId, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let feed = feed(window.window_handle().window_id(), cx)?;
    let has_track = matches!(
        feed.state.bot_admin.music.get(&feed.channel),
        Some(MusicState::Available(s)) if s.track.is_some()
    );
    if !stage_shows(Some(&feed), channel, has_track) {
        return None;
    }
    playhead_tick(
        feed.clock_runs && playhead_runs(feed.state.bot_admin.music.get(&feed.channel)),
        window,
        cx,
    );
    element(
        &feed,
        NowPlayingVariant::Stage,
        "now-playing-stage",
        false,
        None,
        false,
    )
    .map(IntoElement::into_any_element)
}

/// music.tsx `useChannelPlayer`'s `running`: a playing track with the Bot's stamp, the playhead that moves on its own.
pub fn playhead_runs(state: Option<&MusicState>) -> bool {
    matches!(state, Some(MusicState::Available(s)) if s.track.is_some() && !s.paused && s.clock.is_some())
}

/// What keeps one window's playhead clock: whether a running playhead was drawn since the last tick, and whether the
/// clock runs.
#[derive(Default)]
struct PlayheadTick {
    drawn: bool,
    running: bool,
}

/// music.tsx `usePlayheadNow` (Ruling AI): a 1 s clock while a playhead runs. Each draw of a running playhead (the dock,
/// the stage bar, a live card) marks the window; one timer per window repaints it a second later, and stops at the first
/// tick with no such draw since the last (the track paused or ended, the bar or the card went, the window was released
/// or is not drawn). The playhead itself is read from the device clock at the draw, so every view in the window shows
/// the same time.
fn playhead_tick(running: bool, window: &mut Window, cx: &mut App) {
    if !running {
        return;
    }
    let id = window.window_handle().window_id();
    let tick = crate::per_window::get_mut::<PlayheadTick>(id, cx);
    tick.drawn = true;
    if std::mem::replace(&mut tick.running, true) {
        return;
    }
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(1))
                .await;
            let go = cx.update(|cx| {
                // A closed window's state is gone (`per_window::window_closed`): its clock stops.
                if crate::per_window::get::<PlayheadTick>(id, cx).is_none() {
                    return false;
                }
                let tick = crate::per_window::get_mut::<PlayheadTick>(id, cx);
                let go = std::mem::replace(&mut tick.drawn, false);
                if !go {
                    tick.running = false;
                }
                go
            });
            if !go || handle.update(cx, |_, window, _| window.refresh()).is_err() {
                break;
            }
        }
    })
    .detach();
}

/// What the card shows of one player, as `useMusicCard` tells them apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardPhase {
    /// The Bot is not in that voice channel's call (or its player cannot be read): "{bot} left voice".
    Left,
    /// The Bot is in the room but no snapshot has been read yet: neutral, never "left voice" for a moment.
    Neutral,
    /// The announced track is no longer the one playing.
    Ended,
    /// The announced track is the one playing: the live player.
    Live,
}

/// `useMusicCard`: the card's phase and view for the announcement of queue item `item`, in `room`. `state` is what the
/// client holds of the player of that voice channel (`None`: nothing read yet).
#[allow(clippy::too_many_arguments)]
pub fn card_view_of(
    bot_in_room: bool,
    state: Option<&MusicState>,
    item: &str,
    room: &str,
    bot: &str,
    name_of: NameOf<'_>,
    in_call: bool,
    now_ms: u64,
) -> (CardPhase, PlayerView) {
    let quiet = |meta: String, blocked: String| PlayerView {
        track: None,
        position_s: 0.0,
        playing: false,
        meta,
        volume: None,
        can_control: false,
        blocked,
        queue: Vec::new(),
    };
    if !bot_in_room {
        return (
            CardPhase::Left,
            view_of(None, room, bot, name_of, in_call, now_ms),
        );
    }
    match state {
        None => (CardPhase::Neutral, quiet(room.to_owned(), String::new())),
        // `musicView` with a status that is not `available`.
        Some(MusicState::Unavailable) => (
            CardPhase::Left,
            view_of(None, room, bot, name_of, in_call, now_ms),
        ),
        Some(MusicState::Available(s)) if s.track.as_ref().is_none_or(|t| t.id != item) => {
            let ended = tf("music.ended", &[("bot", bot), ("room", room)]);
            (CardPhase::Ended, quiet(ended.clone(), ended))
        }
        Some(MusicState::Available(s)) => (
            CardPhase::Live,
            view_of(Some(s), room, bot, name_of, in_call, now_ms),
        ),
    }
}

/// The card's gap above it (MessageRow.css `.d-message-row__card`'s `margin-top`).
const CARD_MARGIN: f32 = 6.0;

/// The height of a card in `phase` (Task 9): an ended card is one line of text under the card's margin, with no art, bar,
/// controls or queue; the others are the player's (`NowPlaying::card_height`).
pub fn card_height_of(phase: CardPhase, queue_rows: usize, queue_open: bool) -> f32 {
    match phase {
        CardPhase::Ended => CARD_MARGIN + ended_line_height(),
        _ => CARD_MARGIN + NowPlaying::card_height(queue_rows, queue_open),
    }
}

fn ended_line_height() -> f32 {
    dilla_desktop_ui::text::line_height(dilla_desktop_ui::tokens::text::SM, 1.4)
}

/// The card's width: NowPlaying.css's 440px inside its 1px edge.
const CARD_WIDTH: f32 = 442.0;

/// One window's cards: the players this window reads for the cards on its screen.
#[derive(Default)]
struct WindowCards {
    /// The client the reads went to (weakly: a release never waits for it).
    client: Option<std::rc::Weak<Client>>,
    /// The voice channels with a card on screen and the Bot in the room, as the last frame had them.
    reading: BTreeSet<ChannelId>,
    /// Each read channel's read again for the track's end.
    track_end: BTreeMap<ChannelId, TrackEnd>,
}

/// The device clock the playhead runs on: the shell's frozen one in a fixture.
pub fn clock_ms(clock: crate::screens::shell::Clock) -> u64 {
    match clock {
        crate::screens::shell::Clock::Local => device_now_ms(),
        crate::screens::shell::Clock::Fixed { now, .. } => now * 1000,
    }
}

/// The card under the Bot's "started music" message (MessageItem.tsx `MusicMessageCard`): `None` for any other message or
/// one that is not shown (the card shows for a readable row only). `last` is whether the row is the log's last, which hides
/// its empty attachments slot: the web's card is a grid item with the grid's gap and its own 6px margin in front of that
/// slot, so the card sits where it does whichever the row is.
pub fn music_card(
    item: &dilla_client::state::TimelineItem,
    ctx: &SlotCx,
    last: bool,
    window: &mut Window,
    cx: &mut App,
) -> Option<Extra> {
    use dilla_client::state::TimelineItemState as S;
    if !matches!(item.state, S::Ok | S::Pending | S::Failed) {
        return None;
    }
    let community = ctx.community?;
    let marker = crate::screens::timeline::announcement_in(&ctx.state, community, item)?;
    let state = &ctx.state;
    let channel = marker.voice_channel;
    let now_ms = clock_ms(ctx.clock);
    let room = state
        .channels
        .iter()
        .find(|c| c.id == channel && c.community_id == community)
        .map_or_else(|| t("music.someRoom").to_owned(), |c| c.name.clone());
    let members = state.members.get(&community).map_or(&[][..], Vec::as_slice);
    let bot = item
        .sender_user
        .map(|u| crate::screens::timeline::user_name(state, members, Some(community), u))
        .unwrap_or_default();
    let name_of = |user: UserId| member_name(state, community, user);
    let call = &state.voice.call;
    let in_call =
        call.phase != dilla_client::calls::CallPhase::Idle && call.channel == Some(channel);
    let (phase, view) = card_view_of(
        bot_in_room(state, channel).is_some(),
        state.bot_admin.music.get(&channel),
        &marker.item,
        &room,
        &bot,
        &name_of,
        in_call,
        now_ms,
    );
    // A live card's playhead moves on the 1 s clock too (a fixture's frozen clock never runs).
    playhead_tick(
        phase == CardPhase::Live
            && matches!(ctx.clock, crate::screens::shell::Clock::Local)
            && playhead_runs(state.bot_admin.music.get(&channel)),
        window,
        cx,
    );
    let key = SharedString::from(item.key.clone());
    let open = window.use_keyed_state(
        (gpui::ElementId::from("now-playing-card-queue"), key.clone()),
        cx,
        |_, _| false,
    );
    let queue_open = *open.read(cx);
    // An ended card is one line: "{bot} played this in {room}", no controls, bar or queue.
    if phase == CardPhase::Ended {
        let pad = CARD_MARGIN - crate::screens::timeline::attachments_slot(last);
        return Some(Extra {
            element: div()
                .debug_selector(|| "music-card-box".to_owned())
                .pt(px(pad))
                .child(
                    dilla_desktop_ui::text::line(
                        view.meta.clone(),
                        dilla_desktop_ui::tokens::text::SM,
                        ended_line_height(),
                        dilla_desktop_ui::tokens::color::FG_3,
                    )
                    .ellipsis(),
                )
                .into_any_element(),
            height: card_height_of(phase, 0, false),
        });
    }
    let mut card_labels = labels(up_next(&view.queue));
    match phase {
        CardPhase::Neutral => card_labels.idle = t("music.region").into(),
        CardPhase::Left | CardPhase::Ended | CardPhase::Live => {}
    }
    let paused = !view.playing;
    let client = ctx.client.as_ref().map(Rc::downgrade);
    let mut player = NowPlaying::new(
        (gpui::ElementId::from("music-card"), key),
        NowPlayingVariant::Card,
        card_labels,
    )
    .track(view.track.clone())
    .position(view.position_s)
    .playing(view.playing)
    .meta(view.meta.clone())
    .bot(bot.clone())
    .can_control(view.can_control, view.blocked.clone())
    .on_refused(refused_press(
        client.clone(),
        channel,
        view.blocked.clone(),
        bot.clone(),
    ))
    .queue(view.queue.clone(), queue_open)
    .on_toggle(control(
        client.clone(),
        channel,
        |m, ch, paused| m.pause(ch, !paused, None),
        paused,
        bot.clone(),
    ))
    .on_skip(control(
        client.clone(),
        channel,
        |m, ch, _| m.skip(ch, None),
        paused,
        bot.clone(),
    ))
    .on_stop(control(
        client,
        channel,
        |m, ch, _| m.stop(ch, None),
        paused,
        bot.clone(),
    ))
    .on_queue_toggle(move |next, _, cx| {
        open.update(cx, |o, cx| {
            *o = next;
            cx.notify();
        })
    });
    if let Some(volume) = view.volume {
        player = player.volume(tf("music.volume", &[("n", &volume.to_string())]));
    }
    // The part's box starts under the attachments slot (and the grid's gap): the card's own margin less the slot.
    let width = crate::screens::reactions::column_width(window, cx).min(CARD_WIDTH);
    let pad = CARD_MARGIN - crate::screens::timeline::attachments_slot(last);
    Some(Extra {
        // A block: the message column's width up to the card's 442px (the extras sit in an absolute box that shrinks to its
        // content, so the width is set). The head's text is ellipsised, so the height does not depend on it.
        element: div()
            .debug_selector(|| "music-card-box".to_owned())
            .flex()
            .flex_col()
            .w(px(width))
            .pt(px(pad))
            .child(player)
            .into_any_element(),
        height: card_height_of(phase, view.queue.len(), queue_open),
    })
}

/// Called once per frame by the timeline of `window` with the voice channels of the "started music" rows that intersect its
/// viewport, the `state` they were drawn from, the `client` they act on and the clock `now_ms`: the card reads the player
/// only while the Bot is in that room and the card is on screen (Decision D10, as music.tsx's `botInRoom && visible`). A
/// channel that has just come on screen is read; each one is read again a second after its track should end
/// ([`refresh_after_ms`]); and the client is told which channels the windows watch, for the Bot's hints of them
/// (`set_watched`, the union over this client's windows). A frame with no card on screen passes an empty set; a frame with
/// no log at all calls [`cards_off_screen`].
pub fn card_on_screen(
    window: gpui::WindowId,
    channels: BTreeSet<ChannelId>,
    state: &AppState,
    client: Option<&Rc<Client>>,
    now_ms: u64,
    cx: &mut App,
) {
    let Some(client) = client else {
        return;
    };
    let reading: BTreeSet<ChannelId> = channels
        .into_iter()
        .filter(|ch| bot_in_room(state, *ch).is_some())
        .collect();
    let cards = crate::per_window::get_mut::<WindowCards>(window, cx);
    cards.client = Some(Rc::downgrade(client));
    let before = std::mem::replace(&mut cards.reading, reading.clone());
    for channel in reading.difference(&before) {
        drop(client.music().refresh(*channel));
    }
    for channel in &reading {
        let snapshot = match state.bot_admin.music.get(channel) {
            Some(MusicState::Available(s)) => Some(s),
            _ => None,
        };
        let key = snapshot.map(|s| (*channel, s.revision));
        let kept = crate::per_window::get_mut::<WindowCards>(window, cx)
            .track_end
            .get(channel)
            .is_some_and(|t| t.key == key);
        if kept {
            continue;
        }
        let weak = Rc::downgrade(client);
        let channel = *channel;
        let timer = snapshot
            .and_then(|s| refresh_after_ms(s, now_ms))
            .map(|ms| {
                cx.spawn(async move |cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(ms))
                        .await;
                    if let Some(client) = weak.upgrade() {
                        drop(client.music().refresh(channel));
                    }
                })
            });
        crate::per_window::get_mut::<WindowCards>(window, cx)
            .track_end
            .insert(channel, TrackEnd { key, _timer: timer });
    }
    crate::per_window::get_mut::<WindowCards>(window, cx)
        .track_end
        .retain(|ch, _| reading.contains(ch));
    publish_watched(client, cx);
}

/// `window` draws no message log (another screen, a voice stage in its place, no channel): none of its cards is on screen,
/// so its reads, its track-end timers and its share of the watched channels go (Decision D10).
pub fn cards_off_screen(window: gpui::WindowId, cx: &mut App) {
    if crate::per_window::get::<WindowCards>(window, cx).is_none() {
        return;
    }
    let cards = crate::per_window::get_mut::<WindowCards>(window, cx);
    let client = cards.client.as_ref().and_then(std::rc::Weak::upgrade);
    cards.reading.clear();
    cards.track_end.clear();
    if let Some(client) = client {
        publish_watched(&client, cx);
    }
}

/// Tells `client` which channels its windows' cards watch: the union over the windows that read through it.
fn publish_watched(client: &Rc<Client>, cx: &mut App) {
    let mut watched = BTreeSet::new();
    crate::per_window::each_mut::<WindowCards>(cx, |_, cards| {
        let ours = cards
            .client
            .as_ref()
            .is_some_and(|c| std::ptr::eq(c.as_ptr(), Rc::as_ptr(client)));
        if ours {
            watched.extend(cards.reading.iter().copied());
        }
    });
    client.music().set_watched(watched);
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_client::state::bot_admin::{PlayheadClock, Repeat};

    fn track(id: &str, title: &str, requester: Option<UserId>) -> MusicTrack {
        MusicTrack {
            id: id.to_owned(),
            title: title.to_owned(),
            artist: "Artist".to_owned(),
            album: None,
            duration_ms: 214_000,
            requester,
        }
    }

    fn snapshot() -> MusicSnapshot {
        MusicSnapshot {
            revision: 3,
            track: Some(track("a", "Harbour Lights", Some(UserId([1; 16])))),
            queue: vec![track("b", "Second", None)],
            queue_total: None,
            position_ms: 37_000,
            volume: 75,
            paused: false,
            shuffle: false,
            repeat: Repeat::Off,
            can_control: true,
            clock: Some(PlayheadClock {
                elapsed_ms: 1_000,
                received_at_ms: 10_000,
            }),
        }
    }

    /// Live bug 2026-12-04: the dock showed a paused track and refused a DJ from a `can_control: false` read taken earlier.
    /// The press reads the player again and only the fresh snapshot may refuse.
    #[test]
    fn a_stale_can_control_is_re_read_before_refusing() {
        use std::cell::Cell;
        use std::task::{Context, Poll, Waker};
        let fresh_with = |can: bool, paused: bool| {
            let mut s = snapshot();
            s.can_control = can;
            s.paused = paused;
            s
        };
        let decide =
            |answer: Result<(), MusicError>, was: Option<bool>, fresh: Option<MusicSnapshot>| {
                let (tx, rx) = tokio::sync::oneshot::channel();
                let asked = Cell::new(false);
                let mut fut = Box::pin(re_read_before_refusing(rx, was, || {
                    asked.set(true);
                    fresh
                }));
                let mut cx = Context::from_waker(Waker::noop());
                assert!(
                    fut.as_mut().poll(&mut cx).is_pending(),
                    "it waits for the read"
                );
                assert!(
                    !asked.get(),
                    "the snapshot is not looked at before the read answers"
                );
                tx.send(answer).unwrap();
                match fut.as_mut().poll(&mut cx) {
                    Poll::Ready(out) => out,
                    Poll::Pending => panic!("the read answered"),
                }
            };
        use dilla_client::features::music::MusicError;
        // The stale snapshot said no; the fresh one says yes (the DJ's own resume): the control runs.
        assert_eq!(
            decide(Ok(()), Some(true), Some(fresh_with(true, true))),
            BlockedPress::Run
        );
        // Still no on a fresh snapshot: now it is a refusal.
        assert_eq!(
            decide(Ok(()), Some(true), Some(fresh_with(false, true))),
            BlockedPress::Refuse
        );
        // The read failed: not a permission refusal.
        assert_eq!(
            decide(
                Err(MusicError::Conflict),
                Some(true),
                Some(fresh_with(false, true))
            ),
            BlockedPress::Unreadable
        );
        assert_eq!(decide(Ok(()), None, None), BlockedPress::Unreadable);
        // The player was resumed meanwhile: the press would pause it, so nothing runs.
        assert_eq!(
            decide(Ok(()), Some(true), Some(fresh_with(true, false))),
            BlockedPress::Changed
        );
    }

    fn names(user: UserId) -> String {
        if user == UserId([1; 16]) {
            "Ada".to_owned()
        } else {
            String::new()
        }
    }

    /// A community with a voice channel "Lounge" whose call holds this device and, with `bot_in`, the pinned Bot "Mr. Kim".
    fn in_call(bot_in: bool, phase: dilla_client::calls::CallPhase) -> (AppState, ChannelId) {
        use dilla_client::state::bot::{BotCatalogView, BotStatus, BotStatusState};
        use dilla_client::state::voice::{VoiceCall, VoiceParticipant};
        let (community, channel, bot) = (CommunityId([7; 16]), ChannelId([8; 16]), UserId([9; 16]));
        let mut s = AppState::default();
        s.channels.push(dilla_client::state::channels::Channel {
            id: channel,
            community_id: community,
            kind: 1,
            mode: 0,
            name: "Lounge".into(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: Default::default(),
            private: false,
        });
        s.bot.catalogs.insert(
            community,
            BotCatalogView {
                revision: 1,
                commands: Vec::new(),
                status: BotStatus {
                    state: BotStatusState::Ready,
                    since: None,
                },
                bot_channels: None,
                bot_user: Some(bot),
                fingerprint: None,
            },
        );
        let me = VoiceParticipant {
            user_id: UserId([1; 16]),
            device_id: dilla_client::state::DeviceId([1; 16]),
            flags: 0,
            own: true,
        };
        let mut participants = vec![me];
        if bot_in {
            participants.push(VoiceParticipant {
                user_id: bot,
                device_id: dilla_client::state::DeviceId([9; 16]),
                flags: 0,
                own: false,
            });
        }
        s.voice.calls.insert(
            channel,
            VoiceCall {
                call_id: [3; 16],
                participants,
            },
        );
        // The renamed Bot (`PATCH /bot/profile`): its member row names it.
        s.members.insert(
            community,
            vec![dilla_client::state::Member {
                user_id: bot,
                username: "bot-7f3a".into(),
                display: "Mr. Kim".into(),
                kind: 1,
                role_ids: Vec::new(),
                status_msg: String::new(),
                bio: String::new(),
            }],
        );
        s.voice.call.phase = phase;
        s.voice.call.channel = Some(channel);
        s.voice.call.community = Some(community);
        (s, channel)
    }

    /// Integration 3, step 5: the shell provides the dock's feed exactly while this device is in a call with the
    /// community's pinned Bot in it: the call's channel, its name and the Bot's name.
    #[test]
    fn the_stage_bar_is_only_for_the_calls_own_channel() {
        use dilla_client::calls::CallPhase;
        let (s, a) = in_call(true, CallPhase::In);
        let b = ChannelId([5; 16]);
        let feed = feed_of(&Arc::new(s), None, 0).expect("a feed");
        assert!(stage_shows(Some(&feed), a, true));
        assert!(
            !stage_shows(Some(&feed), b, true),
            "another channel's stage"
        );
        assert!(!stage_shows(Some(&feed), a, false), "nothing playing");
        assert!(!stage_shows(None, a, true), "not in a call with the Bot");
    }

    /// Jonas 2026-12-04: with the Bot in this device's call, an unreadable player still draws the dock's row, with a neutral
    /// line naming the Bot, and its pause and skip.
    #[test]
    fn the_dock_row_draws_while_the_player_is_unavailable() {
        use dilla_client::calls::CallPhase;
        let (mut s, channel) = in_call(true, CallPhase::In);
        assert!(
            dock_element_of(&feed_of(&Arc::new(s.clone()), None, 0).unwrap()).is_none(),
            "nothing read yet: no row"
        );
        s.bot_admin.music.insert(channel, MusicState::Unavailable);
        let feed = feed_of(&Arc::new(s.clone()), None, 0).unwrap();
        assert!(
            dock_element_of(&feed).is_some(),
            "unavailable: the row draws"
        );
        assert_eq!(
            unavailable_line(&feed).as_deref(),
            Some("Mr. Kim’s player is not available right now")
        );
        let mut idle = snapshot();
        idle.track = None;
        s.bot_admin
            .music
            .insert(channel, MusicState::Available(idle));
        let feed = feed_of(&Arc::new(s.clone()), None, 0).unwrap();
        assert_eq!(
            unavailable_line(&feed),
            None,
            "an idle Bot's player is read, not unavailable"
        );
        s.bot_admin
            .music
            .insert(channel, MusicState::Available(snapshot()));
        let feed = feed_of(&Arc::new(s), None, 0).unwrap();
        assert_eq!(unavailable_line(&feed), None, "a track: the usual row");
    }

    /// The DJ permission's hint names the community's own Bot (its member row), the fallback only while it is unknown.
    #[test]
    fn the_music_permission_hint_names_the_bot() {
        use crate::screens::bot_admin::{community_bot_name, perm_hint};
        use dilla_client::calls::CallPhase;
        let (s, _) = in_call(true, CallPhase::In);
        let bot = community_bot_name(&s, CommunityId([7; 16]));
        assert_eq!(bot, "Mr. Kim");
        assert_eq!(
            perm_hint("music", &bot),
            "Play, queue, skip, stop and set volume with Mr. Kim in voice"
        );
        assert_eq!(
            community_bot_name(&AppState::default(), CommunityId([7; 16])),
            "Glenn"
        );
        assert_eq!(perm_hint("moderate", &bot), t("perm.moderate.hint"));
    }

    /// Review of round 2: the unavailable row's toggle is a real toggle. Playing (the default) it shows pause and sends a
    /// pause; once the Bot took that pause it shows play and sends a resume. A snapshot, or another call, clears it.
    #[gpui::test]
    fn the_unavailable_toggle_pauses_and_resumes(cx: &mut gpui::TestAppContext) {
        use dilla_client::calls::CallPhase;
        assert_eq!(
            unavailable_toggle(false),
            (true, true),
            "shows pause, sends a pause"
        );
        assert_eq!(
            unavailable_toggle(true),
            (false, false),
            "shows play, sends a resume"
        );
        let w = cx
            .add_empty_window()
            .update(|w, _| w.window_handle().window_id());
        let (mut s, channel) = in_call(true, CallPhase::In);
        s.bot_admin.music.insert(channel, MusicState::Unavailable);
        let unavailable = Arc::new(s.clone());
        cx.update(|cx| {
            follow_in(w, &unavailable, None, 0, &mut |_, _| {}, cx);
            assert!(!unavailable_paused(w, cx));
            set_unavailable_paused(w, channel, true, cx);
            assert!(unavailable_paused(w, cx), "the Bot took the pause");
            follow_in(w, &unavailable, None, 0, &mut |_, _| {}, cx);
            assert!(unavailable_paused(w, cx), "kept while still unavailable");
            set_unavailable_paused(w, ChannelId([5; 16]), false, cx);
            assert!(
                unavailable_paused(w, cx),
                "another call's answer changes nothing"
            );
            s.bot_admin
                .music
                .insert(channel, MusicState::Available(snapshot()));
            follow_in(w, &Arc::new(s.clone()), None, 0, &mut |_, _| {}, cx);
            assert!(!unavailable_paused(w, cx), "a snapshot clears it");
        });
    }

    /// A refused control's toast names the community's own Bot, not the prototype's placeholder.
    #[test]
    fn a_refused_control_names_the_bot() {
        use dilla_client::features::music::MusicError;
        assert_eq!(
            toast_text(&MusicError::OperationUnavailable, "Dilla Bot"),
            "Dilla Bot couldn't do that right now. Try again."
        );
        assert_eq!(
            toast_text(&MusicError::Unavailable, "Dilla Bot"),
            "Dilla Bot couldn't load that track. Try again or try another link."
        );
        assert_eq!(
            toast_text(&MusicError::Unavailable, ""),
            "Glenn couldn't load that track. Try again or try another link.",
            "no name known: the fallback"
        );
        assert_eq!(
            toast_text(&MusicError::Forbidden, "Dilla Bot"),
            t("music.blocked.dj")
        );
    }

    #[test]
    fn the_feed_follows_a_call_with_the_bot_in_it() {
        use dilla_client::calls::CallPhase;
        let (s, channel) = in_call(true, CallPhase::In);
        let feed = feed_of(&Arc::new(s), None, 5).expect("in a call with the Bot");
        assert_eq!(feed.channel, channel);
        assert_eq!(feed.community, CommunityId([7; 16]));
        assert_eq!(
            (feed.room.as_str(), feed.bot.as_str()),
            ("Lounge", "Mr. Kim")
        );
        assert_eq!(feed.now_ms, 5);
        let (s, _) = in_call(false, CallPhase::In);
        assert!(
            feed_of(&Arc::new(s), None, 5).is_none(),
            "the Bot is not in the call"
        );
        let (s, _) = in_call(true, CallPhase::Joining);
        assert!(
            feed_of(&Arc::new(s), None, 5).is_none(),
            "not in the call yet"
        );
        let (mut s, _) = in_call(true, CallPhase::In);
        s.bot.catalogs.clear();
        assert!(feed_of(&Arc::new(s), None, 5).is_none(), "no pinned Bot");
    }

    /// Integration 3, final review C1: each window keeps its own feed and track-end read. Window B's publishes (no call,
    /// or a call of its own) never touch window A's feed, so A's dock keeps its room and its controls the client of A's
    /// feed, and A's player is read once when its call starts, however often B publishes.
    #[gpui::test]
    fn each_window_keeps_its_own_music_feed(cx: &mut gpui::TestAppContext) {
        use dilla_client::calls::CallPhase;
        let a = cx
            .add_empty_window()
            .update(|w, _| w.window_handle().window_id());
        let b = cx
            .add_empty_window()
            .update(|w, _| w.window_handle().window_id());
        let (in_a, a_channel) = in_call(true, CallPhase::In);
        let in_a = Arc::new(in_a);
        let idle_b = Arc::new(AppState::default());
        let (mut in_b, _) = in_call(true, CallPhase::In);
        let b_channel = ChannelId([5; 16]);
        let lounge = in_b.voice.calls.remove(&ChannelId([8; 16])).unwrap();
        in_b.voice.calls.insert(b_channel, lounge);
        in_b.channels[0].id = b_channel;
        in_b.channels[0].name = "Den".into();
        in_b.voice.call.channel = Some(b_channel);
        let in_b = Arc::new(in_b);
        let reads = std::cell::RefCell::new(Vec::new());
        cx.update(|cx| {
            let mut read = |ch: ChannelId, _: &mut App| reads.borrow_mut().push(ch);
            follow_in(a, &in_a, None, 1, &mut read, cx);
            for _ in 0..5 {
                follow_in(b, &idle_b, None, 1, &mut read, cx);
                follow_in(a, &in_a, None, 1, &mut read, cx);
            }
            let fa = feed(a, cx).expect("A's feed");
            assert_eq!((fa.channel, fa.room.as_str()), (a_channel, "Lounge"));
            assert!(feed(b, cx).is_none(), "B has no call");
            follow_in(b, &in_b, None, 1, &mut read, cx);
            let fa = feed(a, cx).expect("A's feed");
            let fb = feed(b, cx).expect("B's feed");
            assert_eq!((fa.channel, fa.room.as_str()), (a_channel, "Lounge"));
            assert_eq!((fb.channel, fb.room.as_str()), (b_channel, "Den"));
        });
        assert_eq!(
            *reads.borrow(),
            vec![a_channel, b_channel],
            "one read per call start"
        );
    }

    /// Screens-b review I1 (music.tsx `usePlayheadNow`, Ruling AI): while a track plays with the Bot's stamp, the dock
    /// repaints once a second and draws the playhead at the device clock of that draw, the clock the card reads too; a
    /// paused track stops the clock.
    #[gpui::test]
    fn the_playhead_ticks_each_second_while_a_track_plays(cx: &mut gpui::TestAppContext) {
        use dilla_client::calls::CallPhase;
        use gpui::{Context, Render};

        #[derive(Default)]
        struct Host {
            renders: usize,
            shown: Option<f64>,
        }
        impl Render for Host {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                self.renders += 1;
                let w = window.window_handle().window_id();
                self.shown =
                    feed(w, cx).and_then(|f| match f.state.bot_admin.music.get(&f.channel) {
                        Some(MusicState::Available(s)) => Some(
                            view_of(
                                Some(s),
                                &f.room,
                                &f.bot,
                                &|_| String::new(),
                                true,
                                f.draw_now_ms(),
                            )
                            .position_s,
                        ),
                        _ => None,
                    });
                div().children(compact_in_dock((1.0, 0.0), window, cx))
            }
        }

        cx.update(crate::install);
        cx.update(|cx| cx.set_reduce_motion(true));
        TEST_NOW_MS.with(|n| n.set(Some(10_000)));
        let (host, vcx) = cx.add_window_view(|_, _| Host::default());
        let w = vcx.update(|window, _| window.window_handle().window_id());
        let publish = |vcx: &mut gpui::VisualTestContext, snapshot: MusicSnapshot| {
            let (mut s, channel) = in_call(true, CallPhase::In);
            s.bot_admin
                .music
                .insert(channel, MusicState::Available(snapshot));
            vcx.update(|_, cx| {
                follow_in(w, &Arc::new(s), None, 10_000, &mut |_, _| {}, cx);
                // A running client's feed (the unit test has none to pass).
                crate::per_window::get_mut::<WindowMusic>(w, cx)
                    .feed
                    .as_mut()
                    .expect("a feed")
                    .clock_runs = true;
            });
            host.update(vcx, |_, cx| cx.notify());
            vcx.run_until_parked();
        };
        let run = |vcx: &mut gpui::VisualTestContext, ms: u64| {
            for _ in 0..ms / 100 {
                vcx.executor()
                    .advance_clock(std::time::Duration::from_millis(100));
                vcx.run_until_parked();
                vcx.update(|window, cx| window.simulate_next_frame(cx));
                vcx.run_until_parked();
            }
        };
        publish(vcx, snapshot());
        assert_eq!(host.read_with(vcx, |h, _| h.shown), Some(38.0));
        let before = host.read_with(vcx, |h, _| h.renders);
        TEST_NOW_MS.with(|n| n.set(Some(12_000)));
        run(vcx, 2_000);
        let ticked = host.read_with(vcx, |h, _| h.renders) - before;
        assert_eq!(ticked, 2, "one repaint a second");
        assert_eq!(
            host.read_with(vcx, |h, _| h.shown),
            Some(40.0),
            "37 s + the Bot's 1 s + 2 s of device time"
        );
        assert_eq!(
            clock_ms(crate::screens::shell::Clock::Local),
            feed(w, &vcx.app.borrow()).unwrap().draw_now_ms(),
            "the card's clock is the dock's"
        );
        // Paused: the clock stops (at most the tick already armed lands).
        let mut paused = snapshot();
        paused.paused = true;
        paused.revision = 4;
        publish(vcx, paused);
        let before = host.read_with(vcx, |h, _| h.renders);
        run(vcx, 3_000);
        assert!(
            host.read_with(vcx, |h, _| h.renders) - before <= 1,
            "no clock while paused"
        );
        TEST_NOW_MS.with(|n| n.set(None));
    }

    /// Final review I1: the Bot in the call with no track (`music.idleIn`) draws nothing in the dock, so the panel has no
    /// now-playing section and is as tall as without the Bot; a track adds the section, and its end takes it away again.
    #[gpui::test]
    fn an_idle_bot_leaves_no_gap_under_the_panel(cx: &mut gpui::TestAppContext) {
        use dilla_client::calls::CallPhase;
        use gpui::{Context, Render};

        struct Host;
        impl Render for Host {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                div().children(crate::screens::voice::dock(compact_in_dock, window, cx))
            }
        }

        cx.update(crate::install);
        cx.update(|cx| cx.set_reduce_motion(true));
        TEST_NOW_MS.with(|n| n.set(Some(10_000)));
        let (_, vcx) = cx.add_window_view(|_, _| Host);
        let w = vcx.update(|window, _| window.window_handle().window_id());
        let show =
            |vcx: &mut gpui::VisualTestContext, bot_in: bool, snapshot: Option<MusicSnapshot>| {
                let (mut s, channel) = in_call(bot_in, CallPhase::In);
                if let Some(snapshot) = snapshot {
                    s.bot_admin
                        .music
                        .insert(channel, MusicState::Available(snapshot));
                }
                let s = Arc::new(s);
                vcx.update(|window, cx| {
                    follow_in(w, &s, None, 10_000, &mut |_, _| {}, cx);
                    crate::screens::voice::sync(w, s, None, cx);
                    window.refresh();
                });
                vcx.run_until_parked();
                vcx.debug_bounds("voice-dock")
                    .map(|b| f32::from(b.size.height))
            };
        let status_only = show(vcx, false, None).expect("the panel");
        let mut idle = snapshot();
        idle.track = None;
        let with_idle_bot = show(vcx, true, Some(idle.clone())).expect("the panel");
        assert!(
            vcx.debug_bounds("now-playing-title").is_none(),
            "an idle Bot draws no now-playing row"
        );
        assert_eq!(with_idle_bot, status_only, "no gap under the panel");
        let playing = show(vcx, true, Some(snapshot())).expect("the panel");
        assert!(playing > status_only, "a track adds the section");
        let after = show(vcx, true, Some(idle)).expect("the panel");
        assert_eq!(
            after, status_only,
            "the track ends: the panel is as short as before"
        );
        TEST_NOW_MS.with(|n| n.set(None));
    }

    /// Integration 3, step 5: the player is read again a second after the playing track should end (music.tsx), never
    /// while paused or without a track.
    #[test]
    fn the_player_is_read_again_a_second_after_the_track_ends() {
        let s = snapshot();
        // At 10 s the playhead is 37 s + 1 s; the track is 214 s long.
        assert_eq!(refresh_after_ms(&s, 10_000), Some(214_000 - 38_000 + 1_000));
        let mut paused = snapshot();
        paused.paused = true;
        assert_eq!(refresh_after_ms(&paused, 10_000), None);
        let mut none = snapshot();
        none.track = None;
        assert_eq!(refresh_after_ms(&none, 10_000), None);
    }

    #[test]
    fn a_playing_track_names_its_requester_and_runs_on_from_the_bots_stamp() {
        let v = view_of(Some(&snapshot()), "harbour", "Glenn", &names, true, 12_000);
        assert_eq!(v.meta, "YouTube · requested by Ada · harbour");
        assert!(v.playing && v.can_control);
        // 37 s + the Bot's 1 s + 2 s of local time since the snapshot arrived.
        assert_eq!(v.position_s, 40.0);
        assert_eq!(v.volume, Some(75));
        assert_eq!(v.queue.len(), 2);
        assert!(v.queue[0].current && !v.queue[1].current);
        assert_eq!(up_next(&v.queue), 1);
    }

    #[test]
    fn a_track_with_no_recorded_requester_leaves_the_name_out() {
        let mut s = snapshot();
        s.track = Some(track("a", "T", None));
        let v = view_of(Some(&s), "harbour", "Glenn", &names, true, 12_000);
        assert_eq!(v.meta, "YouTube · harbour");
    }

    #[test]
    fn an_idle_player_says_it_is_idle_in_the_room() {
        let mut s = snapshot();
        s.track = None;
        s.queue.clear();
        let v = view_of(Some(&s), "harbour", "Glenn", &names, true, 0);
        assert_eq!(
            v.meta,
            "Glenn is idle in harbour. /play starts the next one."
        );
        assert_eq!(v.track, None);
        assert!(v.queue.is_empty());
    }

    #[test]
    fn without_a_snapshot_the_bot_left_voice_and_a_press_says_so() {
        let v = view_of(None, "harbour", "Glenn", &names, true, 0);
        assert_eq!(v.meta, "Glenn left voice");
        assert_eq!(v.blocked, "Glenn left voice");
        assert!(!v.can_control && v.track.is_none());
    }

    #[test]
    fn without_control_a_press_says_join_the_room_or_ask_a_dj() {
        let mut s = snapshot();
        s.can_control = false;
        let out = view_of(Some(&s), "harbour", "Glenn", &names, false, 0);
        assert_eq!(out.blocked, "Join harbour to control playback");
        let inside = view_of(Some(&s), "harbour", "Glenn", &names, true, 0);
        assert_eq!(
            inside.blocked,
            "A DJ, owner, or administrator must control music in this voice channel."
        );
        assert!(!inside.can_control);
    }

    #[test]
    fn a_paused_player_holds_its_position() {
        let mut s = snapshot();
        s.paused = true;
        let v = view_of(Some(&s), "harbour", "Glenn", &names, true, 99_000);
        assert!(!v.playing);
        assert_eq!(v.position_s, 37.0);
    }

    #[test]
    fn the_queue_toggle_counts_what_is_up_next() {
        assert_eq!(labels(3).queue.as_ref(), "Up next · 3");
    }

    /// The card of a Bot that is not in the voice channel's call: "{bot} left voice", no control.
    #[test]
    fn the_card_says_the_bot_left_when_it_is_not_in_the_room() {
        let (phase, v) = card_view_of(false, None, "i1", "harbour", "Glenn", &names, false, 0);
        assert_eq!(phase, CardPhase::Left);
        assert_eq!(v.meta, "Glenn left voice");
        assert!(!v.can_control);
        // A player that cannot be read while the Bot is in the room counts as the same (`status !== 'available'`).
        let unreadable = MusicState::Unavailable;
        let (phase, v) = card_view_of(
            true,
            Some(&unreadable),
            "i1",
            "harbour",
            "Glenn",
            &names,
            false,
            0,
        );
        assert_eq!(
            (phase, v.meta.as_str()),
            (CardPhase::Left, "Glenn left voice")
        );
    }

    #[test]
    fn the_card_is_neutral_before_the_first_read() {
        let (phase, v) = card_view_of(true, None, "i1", "harbour", "Glenn", &names, false, 0);
        assert_eq!(phase, CardPhase::Neutral);
        assert_eq!(v.meta, "harbour");
        assert!(v.track.is_none() && v.queue.is_empty() && !v.can_control);
    }

    #[test]
    fn a_card_whose_track_no_longer_plays_says_it_ended() {
        let mut s = snapshot();
        s.track = Some(track("i2", "Another", None));
        let other = MusicState::Available(s);
        let (phase, v) = card_view_of(
            true,
            Some(&other),
            "i1",
            "harbour",
            "Glenn",
            &names,
            true,
            0,
        );
        assert_eq!(phase, CardPhase::Ended);
        assert_eq!(v.meta, "Glenn played this in harbour");
        assert_eq!(v.blocked, v.meta);
        assert!(v.queue.is_empty() && v.track.is_none());
        let mut s = snapshot();
        s.track = None;
        let none = MusicState::Available(s);
        let (phase, v) = card_view_of(true, Some(&none), "i1", "harbour", "Glenn", &names, true, 0);
        assert_eq!(phase, CardPhase::Ended);
        assert_eq!(v.meta, "Glenn played this in harbour");
    }

    /// Task 9: an ended card is one line of text: no track, queue or control, and far shorter than the live player.
    #[test]
    fn an_ended_card_has_no_controls() {
        let mut s = snapshot();
        s.track = Some(track("i2", "Another", None));
        let other = MusicState::Available(s);
        let (phase, v) = card_view_of(
            true,
            Some(&other),
            "i1",
            "harbour",
            "Glenn",
            &names,
            true,
            0,
        );
        assert_eq!(phase, CardPhase::Ended);
        assert!(v.track.is_none() && v.queue.is_empty() && !v.can_control);
        assert_eq!(v.meta, "Glenn played this in harbour");
        let one_line = card_height_of(CardPhase::Ended, 2, true);
        assert_eq!(one_line, CARD_MARGIN + ended_line_height());
        assert!(one_line < card_height_of(CardPhase::Live, 0, false) / 2.0);
        assert_eq!(
            card_height_of(CardPhase::Live, 2, true),
            CARD_MARGIN + NowPlaying::card_height(2, true)
        );
    }

    #[test]
    fn the_announced_track_playing_is_live_and_gated_by_dj() {
        let mut s = snapshot();
        s.track = Some(track("i1", "Harbour Lights", Some(UserId([1; 16]))));
        s.can_control = false;
        let playing = MusicState::Available(s);
        let (phase, v) = card_view_of(
            true,
            Some(&playing),
            "i1",
            "harbour",
            "Glenn",
            &names,
            false,
            12_000,
        );
        assert_eq!(phase, CardPhase::Live);
        assert_eq!(v.blocked, "Join harbour to control playback");
        assert!(!v.can_control && v.track.is_some());
        let (_, v) = card_view_of(
            true,
            Some(&playing),
            "i1",
            "harbour",
            "Glenn",
            &names,
            true,
            12_000,
        );
        assert_eq!(v.blocked, t("music.blocked.dj"));
    }

    /// Decision D10: a window that draws no log (another screen, a stage in its place) has none of its cards on screen, so
    /// its reads and track-end timers go, and another window's stay.
    #[gpui::test]
    fn a_window_with_no_log_reads_no_player(cx: &mut gpui::TestAppContext) {
        let a = cx
            .add_empty_window()
            .update(|w, _| w.window_handle().window_id());
        let b = cx
            .add_empty_window()
            .update(|w, _| w.window_handle().window_id());
        let channel = ChannelId([8; 16]);
        cx.update(|cx| {
            for w in [a, b] {
                let cards = crate::per_window::get_mut::<WindowCards>(w, cx);
                cards.reading.insert(channel);
                cards.track_end.insert(
                    channel,
                    TrackEnd {
                        key: Some((channel, 1)),
                        _timer: None,
                    },
                );
            }
            cards_off_screen(a, cx);
            let a_cards = crate::per_window::get::<WindowCards>(a, cx).expect("A's cards");
            assert!(a_cards.reading.is_empty() && a_cards.track_end.is_empty());
            let b_cards = crate::per_window::get::<WindowCards>(b, cx).expect("B's cards");
            assert_eq!(b_cards.reading.len(), 1);
            assert_eq!(b_cards.track_end.len(), 1);
        });
    }

    /// Decision D10: the card's Bot-in-room test is the dock's (a participant of the call is the pinned Bot user).
    #[test]
    fn the_bot_is_in_the_room_when_the_pinned_bot_is_in_its_call() {
        use dilla_client::calls::CallPhase;
        let (s, channel) = in_call(true, CallPhase::In);
        assert_eq!(
            bot_in_room(&s, channel),
            Some((CommunityId([7; 16]), UserId([9; 16])))
        );
        let (s, channel) = in_call(false, CallPhase::In);
        assert_eq!(bot_in_room(&s, channel), None);
    }
}
