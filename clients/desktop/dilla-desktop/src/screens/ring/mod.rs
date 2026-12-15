//! Area **ring** (Task 18): the ring banner, DM calls, blocked calls and the AFK notice.
//!
//! Ports packages/web/src/screens/voice/Ring.tsx (`RingFlow`), the DM call and block parts of VoiceView.tsx
//! (`stageNotice`, `dmCallStart`) and its AFK page (`afkTitle`, `afkExplainer`).
//!
//! - [`ring_banner`] (`slots::overlays`): the banner of incoming rings, read from the window's [`RingEnv`]. Answer leaves
//!   this device's call and joins the ring's DM call through the voice area (`Voice::join_dm`, gated by
//!   `Client::ring().join`); Decline posts the decline. Enter answers and Escape declines the ring with focus; when a
//!   ring arrives while the window is focused, focus moves to it (and never otherwise).
//! - [`block_notice`]: what the voice stage (Task 17) says about a blocked call, and the comparison it offers.
//! - [`afk_page`]: the AFK channel's page body; [`afk_moved`] the move's line for the stage of the channel left.
//! - [`dm_call_start`]: the DM row menu's call (start, or join a live call), or nothing while a block holds it.

pub mod effects;
pub mod keys;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dilla_client::seams::InstanceId;
use dilla_client::state::ring::{BlockWhen, CallBlock, IncomingRing, RingState};
use dilla_client::state::{AppState, ChannelId, CommunityId, UserId};
use dilla_desktop_ui::components::ring::{AfkPage, OnRing, RingBanner, RingFocus, RingRow};
use gpui::{AnyElement, App, AppContext, Global, IntoElement, SharedString, Window, WindowId};

use crate::slots::SlotCx;
use crate::strings::{t, tf};

/// What a window's ring banner reads: its slot context (the state and the client), set by the host on each render.
#[derive(Clone)]
pub struct RingEnv {
    pub ctx: SlotCx,
}

/// Each window's environment and memory: a ring banner belongs to the window (an instance) that drew it.
#[derive(Default)]
struct Windows(Vec<(WindowId, RingEnv, Memory)>);

impl Global for Windows {}

/// What the banner keeps across frames: each ring's focus handles, and the rings already seen (a ring moves focus once,
/// on arrival).
#[derive(Default)]
struct Memory {
    focus: HashMap<SharedString, RingFocus>,
    seen: HashSet<SharedString>,
    /// Where the focus was when a ring took it (Jonas's decision for Task 18): it goes back there when the rings that
    /// held it end or are dismissed.
    back: Option<gpui::FocusHandle>,
}

/// The host's current view for the ring banner, set on each render of the host (the shell, Task 8).
pub fn provide(env: RingEnv, window: &Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let windows = cx.default_global::<Windows>();
    match windows.0.iter_mut().find(|(w, _, _)| *w == id) {
        Some((_, e, _)) => *e = env,
        None => windows.0.push((id, env, Memory::default())),
    }
}

/// Lets go of `client` (Forget, sign-out: `crate::release::release_client`): the windows whose banner read it forget
/// their environment (the next render of a host provides a new one).
pub fn release(client: &std::rc::Rc<dilla_client::Client>, cx: &mut App) {
    // Its notify engine and its badge watcher stop, and its OS notifications go (GPUI parity Packages 4 and 5).
    crate::native::notifier::release(client, cx);
    crate::native::badge::release(client, cx);
    // Its rings' observer stops: their notifications go, and their sound (GPUI gaps Task 3).
    effects::unwatch_client(Rc::as_ptr(client) as usize, cx);
    let gone: Vec<WindowId> = cx
        .default_global::<Windows>()
        .0
        .iter()
        .filter(|(_, env, _)| {
            env.ctx
                .client
                .as_ref()
                .is_some_and(|c| std::rc::Rc::ptr_eq(c, client))
        })
        .map(|(w, _, _)| *w)
        .collect();
    for w in gone {
        window_closed(w, cx);
    }
}

/// `window` closed or let go of its client: its banner's memory goes. The ring sound and notifications are its
/// instance's and ring on (`effects::sync_instance`).
pub fn window_closed(window: WindowId, cx: &mut App) {
    cx.default_global::<Windows>()
        .0
        .retain(|(w, _, _)| *w != window);
}

/// A ring's key: its call and the instance's expires_ts (Ring.tsx `key`).
pub fn ring_key(r: &IncomingRing) -> SharedString {
    SharedString::from(format!("{}:{}", hex(&r.call_id), r.ring_ts))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The ring's line: `call.ring.busy` while this device is in voice (naming where), else `call.ring.incoming`.
pub fn ring_text(r: &IncomingRing, in_call: Option<&str>) -> String {
    match in_call {
        Some(place) if r.busy => tf(
            "call.ring.busy",
            &[("name", &r.caller_name), ("where", place)],
        ),
        _ => tf("call.ring.incoming", &[("name", &r.caller_name)]),
    }
}

/// The ring banner (`slots::overlays`): `None` without a ring. Ring.tsx's `RingFlow`.
pub fn ring_banner(window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let id = window.window_handle().window_id();
    let env = cx
        .try_global::<Windows>()?
        .0
        .iter()
        .find(|(w, _, _)| *w == id)
        .map(|(_, e, _)| e.clone())?;
    let state = env.ctx.state.clone();
    effects::sync(&env.ctx, window, cx);
    // Answer on a notification raised while the instance had no window: this window opened for it and shows the
    // ring, so it answers (after this frame: the answer navigates the shell that is drawing).
    if let Some(key) = effects::take_answer(id, &state.ring.rings, cx) {
        let env = env.clone();
        window.defer(cx, move |window, cx| {
            window.activate_window();
            answer(&env, &key, window, cx);
            cx.activate(true);
        });
    }
    let ring: &RingState = &state.ring;
    let keys: Vec<SharedString> = ring.rings.iter().map(ring_key).collect();
    // Each ring's focus handles, made once; those of rings gone are dropped.
    let mut fresh = Vec::new();
    for k in &keys {
        let exists = cx
            .global::<Windows>()
            .0
            .iter()
            .any(|(w, _, m)| *w == id && m.focus.contains_key(k));
        if !exists {
            fresh.push((k.clone(), RingFocus::new(cx)));
        }
    }
    let focused = window.focused(cx);
    // A ring that held the focus and is gone (answered, declined, ended): where the focus goes next.
    let ring_held_focus = cx
        .global::<Windows>()
        .0
        .iter()
        .find(|(w, _, _)| *w == id)
        .is_some_and(|(_, _, m)| {
            m.focus
                .iter()
                .any(|(k, f)| !keys.contains(k) && f.row.contains_focused(window, cx))
        });
    let (rows_focus, arrived, back) = {
        let memory = &mut cx
            .global_mut::<Windows>()
            .0
            .iter_mut()
            .find(|(w, _, _)| *w == id)?
            .2;
        let in_a_ring = |f: &gpui::FocusHandle| {
            memory
                .focus
                .values()
                .any(|r| r.row == *f || r.answer == *f || r.decline == *f)
        };
        let focus_outside_rings = focused.clone().filter(|f| !in_a_ring(f));
        memory.focus.extend(fresh);
        memory.focus.retain(|k, _| keys.contains(k));
        // The place to go back to is taken when the first ring takes the focus.
        if memory.back.is_none() {
            memory.back = focus_outside_rings;
        }
        let back = (ring_held_focus && keys.is_empty())
            .then(|| memory.back.take())
            .flatten();
        if keys.is_empty() {
            memory.back = None;
        }
        let arrived: Vec<SharedString> = keys
            .iter()
            .filter(|k| !memory.seen.contains(*k))
            .cloned()
            .collect();
        memory.seen.retain(|k| keys.contains(k));
        memory.seen.extend(arrived.iter().cloned());
        let focus: Vec<RingFocus> = keys.iter().map(|k| memory.focus[k].clone()).collect();
        (focus, arrived, back)
    };
    // The rings that held the focus are gone: it goes back where it was when the first one took it.
    if let Some(back) = back {
        window.focus(&back, cx);
    }
    if keys.is_empty() {
        return None;
    }
    // Another ring still rings: a gone ring's focus moves to it.
    if ring_held_focus {
        window.focus(&rows_focus[0].row, cx);
    }
    // A ring that arrives while the window is focused takes the focus (Enter answers, Escape declines); a ring never
    // takes it from another window.
    if let Some(first) = arrived.first()
        && window.is_window_active()
        && let Some(i) = keys.iter().position(|k| k == first)
    {
        window.focus(&rows_focus[i].row, cx);
    }
    let rows = ring
        .rings
        .iter()
        .zip(rows_focus)
        .map(|(r, focus)| RingRow {
            key: ring_key(r),
            name: r.caller_name.clone().into(),
            picture: crate::screens::avatars::user_picture(
                id,
                r.caller,
                dilla_client::features::avatars::FetchPriority::Call,
                cx,
            ),
            text: ring_text(r, ring.in_call.as_deref()).into(),
            busy: r.busy,
            focus,
        })
        .collect();
    let on_answer: OnRing = {
        let env = env.clone();
        Rc::new(move |key, window, cx| answer(&env, key, window, cx))
    };
    let on_decline: OnRing = Rc::new(move |key, window, cx| decline(&env, key, window, cx));
    Some(
        RingBanner::new(
            "ring-banner",
            rows,
            t("call.ring.answer"),
            t("call.ring.decline"),
            on_answer,
            on_decline,
        )
        .region(t("call.ring.region"))
        .into_any_element(),
    )
}

/// A ring's Answer or Decline from outside its banner (the OS notification, the tray; GPUI parity Package 4): it acts
/// only while the ring `key` is still current in `window` (in its client's state now; with no client, in what the
/// window drew last), as beta.5's `current()`. Answer brings the window forward. Answers whether it acted.
pub fn act_on(window: WindowId, key: &SharedString, answer_it: bool, cx: &mut App) -> bool {
    let Some(mut env) = cx.try_global::<Windows>().and_then(|w| {
        w.0.iter()
            .find(|(id, _, _)| *id == window)
            .map(|(_, e, _)| e.clone())
    }) else {
        return false;
    };
    if let Some(client) = &env.ctx.client {
        env.ctx.state = client.state().borrow().clone();
    }
    if find(&env.ctx.state, key).is_none() {
        return false;
    }
    let Some(handle) = cx.windows().into_iter().find(|w| w.window_id() == window) else {
        return false;
    };
    let acted = handle.update(cx, |_, w, cx| {
        if answer_it {
            w.activate_window();
            answer(&env, key, w, cx);
        } else {
            decline(&env, key, w, cx);
        }
    });
    if acted.is_ok() && answer_it {
        cx.activate(true);
    }
    acted.is_ok()
}

/// Answer or Decline from an instance's ring notification (the OS, the tray): it acts only while the ring `key` is still
/// current in `instance` (its client's state now; with no client, what its observer saw last). With a window, the
/// window acts ([`act_on`]). With none (closed to the tray), Answer opens the instance's window, which answers on its
/// first frame showing the ring (a window that does not open leaves no answer waiting), and Decline goes through the
/// client. Answers whether it acted.
pub fn act_on_instance(
    instance: InstanceId,
    key: &SharedString,
    answer_it: bool,
    cx: &mut App,
) -> bool {
    let client = crate::windows::running_client(cx, instance);
    let ring = match &client {
        Some(c) => find(&c.state().borrow(), key).cloned(),
        None => effects::rings_of(instance, cx)
            .into_iter()
            .find(|r| ring_key(r) == *key),
    };
    let Some(ring) = ring else {
        return false;
    };
    let window = crate::native::NativeShell::open_windows(cx)
        .into_iter()
        .find(|(_, i)| *i == Some(instance))
        .map(|(w, _)| w);
    if let Some(window) = window
        && act_on(window, key, answer_it, cx)
    {
        return true;
    }
    if answer_it {
        // Recorded before the window opens: it may draw, and answer, while it opens.
        effects::await_window(instance, key.clone(), cx);
        if crate::native::tray::show_instance(instance, cx) {
            return true;
        }
        effects::drop_answer(instance, cx);
        return false;
    }
    let Some(client) = client else {
        return false;
    };
    let answered = client.ring().decline(ring.call_id, ring.ring_ts);
    cx.background_spawn(async move {
        let _ = answered.await;
    })
    .detach();
    true
}

fn find<'a>(state: &'a AppState, key: &SharedString) -> Option<&'a IncomingRing> {
    state.ring.rings.iter().find(|r| ring_key(r) == *key)
}

/// Answer (Ring.tsx `onAnswer`): the ring's DM opens, then its call. One call per device: a call another instance
/// window is in is left first, and this client's own call is left before the ring area's gate posts anything of the
/// new join (the handover leaves it and waits for its room to close, then `Voice::join_dm` joins through
/// `Ring::join`; calling `Ring::join` here first would start the DM join while the old call is still on).
fn answer(env: &RingEnv, key: &SharedString, window: &mut Window, cx: &mut App) {
    let Some(ring) = find(&env.ctx.state, key) else {
        return;
    };
    crate::screens::dms::navigate(crate::screens::dms::Nav::Dm(ring.channel), window, cx);
    let Some(client) = env.ctx.client.clone() else {
        return;
    };
    let channel = ring.channel;
    crate::screens::voice::after_leaving_other_calls(
        crate::screens::voice::wid(window),
        client.voice(),
        channel,
        move |voice| voice.join_dm(channel),
        cx,
    );
}

/// Decline: only the ring this decline answers (its call and expires_ts); the ring goes here at once.
fn decline(env: &RingEnv, key: &SharedString, _window: &mut Window, cx: &mut App) {
    let Some(client) = env.ctx.client.clone() else {
        return;
    };
    let Some(ring) = find(&env.ctx.state, key) else {
        return;
    };
    let answered = client.ring().decline(ring.call_id, ring.ring_ts);
    cx.background_spawn(async move {
        let _ = answered.await;
    })
    .detach();
}

// ---- the blocked call (VoiceView.tsx `stageNotice`, `joinHeld`) ----

/// What the stage says about a blocked call, and the comparison it offers (the changed contact).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockNotice {
    pub text: String,
    /// `voice.pausedAction` ("compare safety numbers") for the named contact.
    pub compare: Option<UserId>,
    /// Focus moves to the notice once, when this text first shows.
    pub focus_once: bool,
}

/// True while a block holds the join of `channel` back (flow 06: no join button until the cause is gone). A block of a
/// join refused before anything was sent holds until the ring area clears it (its DM's text group or its changed contact
/// cleared, `Ring::refresh_blocks`); a block that only made this device leave a call offers the join again (product walk
/// M10).
pub fn join_held(state: &AppState, channel: ChannelId) -> bool {
    state
        .ring
        .blocked
        .as_ref()
        .is_some_and(|b| b.channel == channel && b.when == BlockWhen::BeforeJoin)
}

/// `stageNotice`'s blocked case for `channel`: `name_of` names the changed contact.
pub fn block_notice(
    state: &AppState,
    channel: ChannelId,
    name_of: impl Fn(UserId) -> String,
) -> Option<BlockNotice> {
    let block: &CallBlock = state
        .ring
        .blocked
        .as_ref()
        .filter(|b| b.channel == channel)?;
    let held = join_held(state, channel);
    let changed = if block.code == "E_UMK_CHANGED" {
        block.changed_user
    } else {
        None
    };
    let mid_call = block.when == BlockWhen::Left;
    let text = if mid_call {
        t(if held {
            "voice.blocked"
        } else {
            "voice.blockedLeft"
        })
        .to_owned()
    } else if let Some(user) = changed {
        tf("voice.blockedChanged", &[("name", &name_of(user))])
    } else {
        t(if held {
            "voice.blockedJoin"
        } else {
            "voice.blockedRetry"
        })
        .to_owned()
    };
    Some(BlockNotice {
        text,
        compare: if mid_call { None } else { changed },
        focus_once: true,
    })
}

/// `dmCallStart`: the DM row menu's call item (`call.start`, or `call.join` while a call is live), or `None` while this
/// device is in that call or a block holds the join.
pub fn dm_call_start(
    state: &AppState,
    channel: ChannelId,
    in_this_call: bool,
    live: bool,
) -> Option<&'static str> {
    if in_this_call || join_held(state, channel) {
        return None;
    }
    Some(if live {
        t("call.join")
    } else {
        t("call.start")
    })
}

// ---- AFK (VoiceView.tsx `afkTitle`, `afkExplainer`; afk.ts) ----

/// `afkTitle`: who is away, as the AFK page's title says it.
pub fn afk_title(away: bool, names: &[String]) -> String {
    if away {
        return t("afk.title.you").to_owned();
    }
    match names {
        [] => t("afk.title.nobody").to_owned(),
        [one] => tf("afk.title.one", &[("name", one)]),
        many => tf(
            "afk.title.many",
            &[("names", &many.join(t("callStage.preview.and")))],
        ),
    }
}

/// `afkExplainer`: the server's timeout in minutes (`Math.round`), or the line for no moves.
pub fn afk_explainer(timeout_seconds: u64) -> String {
    if timeout_seconds == 0 {
        return t("afk.explain.off").to_owned();
    }
    let minutes = (timeout_seconds + 30) / 60;
    if minutes == 1 {
        t("afk.explain.one").to_owned()
    } else {
        tf("afk.explain", &[("minutes", &minutes.to_string())])
    }
}

/// The AFK page's Come back: the voice area's way out of the AFK channel.
pub type OnComeBack = Rc<dyn Fn(&mut Window, &mut App)>;

/// The AFK page of `community`'s built-in AFK channel: the title, the explainer, and Go AFK or Come back. `None` while
/// the community's AFK snapshot is not read (the page asks for it). `come_back` is the voice area's way out (it opens a
/// text channel this person can send in, Jonas Q3).
pub fn afk_page(ctx: &SlotCx, community: CommunityId, come_back: OnComeBack) -> Option<AnyElement> {
    let state = &ctx.state;
    let Some(snapshot) = state.ring.afk.get(&community) else {
        if let Some(client) = ctx.client.clone() {
            drop(client.ring().load_afk(community));
        }
        return None;
    };
    let me = state.account.user_id;
    let away = me.is_some_and(|u| state.ring.is_away(community, u));
    let names: Vec<String> = snapshot
        .away
        .iter()
        .filter(|a| Some(a.user) != me)
        .map(|a| dilla_client::features::ring::name_of(state, a.user))
        .collect();
    let client = ctx.client.clone();
    let page = AfkPage::new(
        "afk-page",
        afk_title(away, &names),
        afk_explainer(snapshot.timeout_seconds),
        t(if away { "afk.comeBack" } else { "afk.go" }),
        move |_, window, cx| {
            if away {
                come_back(window, cx);
            } else if let Some(client) = client.clone() {
                let id = window.window_handle().window_id();
                crate::screens::messages::actions::report_when_done(
                    id,
                    client.ring().go_afk(community),
                    cx,
                );
            }
        },
    );
    Some(page.into_any_element())
}

/// R-AFK4: the line the stage of the channel left shows once after an AFK move ("Moved to {channel} for inactivity",
/// the choice on another device, or a newer device's takeover), with `channel_name` naming the AFK channel.
pub fn afk_moved(state: &AppState, channel_name: impl Fn(ChannelId) -> String) -> Option<String> {
    let notice = state.ring.afk_notice.as_ref()?;
    Some(match notice.reason {
        2 => t("afk.elsewhere").to_owned(),
        3 => t("afk.takenOver").to_owned(),
        // Batch 4, Task 14: a moderator moved this device (the room it was moved to, which may be the AFK channel: the
        // AFK page shows the away state) or cut it from the call.
        4 => tf(
            "voiceMod.moved",
            &[(
                "room",
                &state
                    .ring
                    .afk
                    .get(&notice.community)
                    .and_then(|s| s.moved_to)
                    .map(&channel_name)
                    .unwrap_or_default(),
            )],
        ),
        5 => t("voiceMod.disconnected").to_owned(),
        _ => tf(
            "afk.moved",
            &[(
                "channel",
                &notice.channel.map(&channel_name).unwrap_or_default(),
            )],
        ),
    })
}

#[cfg(test)]
mod failure_tests {
    use dilla_client::ClientError;

    /// R-AFK: Go AFK that the instance refuses is the command error toast in the window of the press, not silence.
    #[gpui::test]
    fn go_afk_failure_toasts(cx: &mut gpui::TestAppContext) {
        let (_, vcx) = cx.add_window_view(|_, _| gpui::Empty);
        let id = vcx.update(|window, _| window.window_handle().window_id());
        let answered = async {
            Ok::<Result<(), ClientError>, ()>(Err(ClientError::Sync("E_FORBIDDEN".into())))
        };
        vcx.update(|_, cx| crate::screens::messages::actions::report_when_done(id, answered, cx));
        vcx.run_until_parked();
        let shown = vcx.update(|_, cx| dilla_desktop_ui::components::toast::current_in(id, cx));
        assert_eq!(
            shown.as_deref(),
            Some(
                crate::strings::tf("shell.banner.commandError", &[("code", "E_FORBIDDEN")])
                    .as_str()
            )
        );
    }
}
