//! The banners over the shell (`slots::banners`): the offline link line, and the version refusals that keep the work.
//!
//! The former web client (tag desktop-v0.1.0-beta.5, packages/web `Shell.tsx` and `packages/web/src/desktop.ts`): while the
//! instance refuses this client, the link line is not drawn (the refusal says why the link is down) and a warn banner takes
//! its place:
//!
//! - `VersionRefused { upgrade: true }` (the instance speaks only newer wires, or said E_UPGRADE_REQUIRED): "Update Dilla to
//!   continue". The app never reloads or reconnects by itself: an open composer, a half-written edit and the route all stay
//!   where they are.
//! - `VersionRefused { upgrade: false, instance: false }` (a plain 4006 `E_VERSION`): "This server needs a newer client", the
//!   same thing to do.
//! - `VersionRefused { upgrade: false, instance: true }` (the instance is the older side, web's `reason: 'instance'`):
//!   "This server needs an update before this app can connect. Ask its admin." with no action: nothing here can help.
//!
//! The first two follow the app's updater: the reason stays, and what the updater does comes after it ([`update_view`]). It
//! checks once by itself when a refusal shows, since what an older check found may be too old for this server as well.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use dilla_client::state::{AccountPhase, AppState, ConnectionStatus};
use gpui::{AnyElement, App, Global, IntoElement, Subscription, Window, WindowId};

use dilla_desktop_ui::a11y::announce_once_polite;
use dilla_desktop_ui::components::banner::{Banner, BannerTone};
use dilla_desktop_ui::components::link_banner::{LinkBanner, LinkStatus};

use crate::screens::messages::composing;
use crate::screens::user_settings::about::updates_sentence;
use crate::slots::SlotCx;
use crate::strings::{t, tf};
use crate::tracked_box;
use crate::updater::{self, Installed, Phase};

/// What the button of a refused client does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateStep {
    /// Look for the update (a copy that replaces itself then downloads it).
    Check,
    /// Restart into the downloaded update.
    Restart,
    /// Open the release page of this tag.
    ReleasePage(String),
    /// Open the Store page: the Store updates this copy.
    StorePage,
    /// Open the Store page: this copy no longer updates.
    MovedToStore,
}

impl UpdateStep {
    fn label(&self) -> &'static str {
        t(match self {
            Self::Check | Self::StorePage => "update.requiredAction",
            Self::Restart => "desktop.update.restart",
            Self::ReleasePage(_) => "desktop.update.releasePage",
            Self::MovedToStore => "desktop.update.moved.row",
        })
    }

    fn run(&self, cx: &mut App) {
        match self {
            Self::Check => check(cx),
            Self::Restart => updater::restart_to_update(cx),
            Self::ReleasePage(tag) => updater::open_release_page(tag, cx),
            Self::StorePage | Self::MovedToStore => updater::open_store_page(cx),
        }
    }
}

/// What a refused client's banner says after its reason (`None`: nothing yet), and what its button does (`None`: it has no
/// button), for a copy installed as `installed` whose updater is in `phase`, with a check under way when `running`. `asked`:
/// a check was started since the refusal showed. What an older one ended with is no answer to it: "no update is ready" says
/// nothing about the version this server wants, and an update it found may be refused as well.
pub fn update_view(
    installed: &Installed,
    phase: &Phase,
    asked: bool,
    running: bool,
) -> (Option<String>, Option<UpdateStep>) {
    let say = |key| Some(t(key).to_owned());
    let about = || Some(updates_sentence(installed, phase, None));
    match installed {
        Installed::Store => {
            let page = updater::store_listed().then_some(UpdateStep::StorePage);
            return (about(), page);
        }
        Installed::MovedToStore => return (about(), Some(UpdateStep::MovedToStore)),
        // No package repository has Dilla: a deb, rpm or Arch copy is updated from the release page as well.
        Installed::SelfUpdating { .. } | Installed::PackageManager | Installed::Manual => {}
    }
    match phase {
        Phase::Checking | Phase::Downloading => (about(), None),
        _ if running => (say("settingsRedesign.about.phase.checking"), None),
        _ if !asked => (None, Some(UpdateStep::Check)),
        Phase::Idle => (say("update.requiredUnavailable"), Some(UpdateStep::Check)),
        Phase::Failed { .. } => (about(), Some(UpdateStep::Check)),
        Phase::Available { version, tag, .. } => {
            let key = "settingsRedesign.about.phase.availableDownload";
            let text = tf(key, &[("version", version)]);
            (Some(text), Some(UpdateStep::ReleasePage(tag.clone())))
        }
        Phase::Ready { .. } => (about(), Some(UpdateStep::Restart)),
    }
}

/// The refusal as the updater sees it. App-wide: an update is the app's, the same in every window and for every account.
#[derive(Default)]
struct Refusal {
    /// The windows that show a refused client.
    windows: HashSet<WindowId>,
    /// A check was started since the first of them did.
    asked: bool,
}

impl Global for Refusal {}

/// Notes whether `window` shows a refused client; answers whether a check was started since this refusal showed.
fn note_refusal(window: WindowId, refused: bool, cx: &mut App) -> bool {
    let open: HashSet<WindowId> = cx.windows().iter().map(|w| w.window_id()).collect();
    let refusal = cx.default_global::<Refusal>();
    refusal.windows.retain(|w| open.contains(w));
    refusal.asked &= !refusal.windows.is_empty();
    if refused {
        refusal.windows.insert(window);
    } else {
        refusal.windows.remove(&window);
        refusal.asked &= !refusal.windows.is_empty();
    }
    refusal.asked
}

/// `window` shows no account any more.
pub fn left(window: WindowId, cx: &mut App) {
    note_refusal(window, false, cx);
}

/// Whether a server refuses this version now: in a window that says so, or for an account that runs without one.
pub fn refused(cx: &App) -> bool {
    let shown = cx.try_global::<Refusal>().is_some_and(|r| {
        cx.windows()
            .iter()
            .any(|w| r.windows.contains(&w.window_id()))
    });
    shown
        || crate::windows::running_instances(cx)
            .into_iter()
            .filter_map(|id| crate::windows::running_client(cx, id))
            .any(|client| plan(&client.state().borrow()).is_some_and(|p| p.needs_update()))
}

/// Starts a check for the refusal. The banner tells how it ends, so no notification does.
fn check(cx: &mut App) {
    if updater::in_place(cx) {
        cx.default_global::<Refusal>().asked = true;
        updater::start_check(false, cx);
    }
}

/// Redraws the banner with each change of the updater.
struct Follow {
    _updates: Subscription,
}

/// The banner of a refused client: `reason`, then what the updater does.
fn update_banner(
    line: &'static str,
    reason: &'static str,
    asked: bool,
    window: &mut Window,
    cx: &mut App,
) -> Banner {
    let _follow = window.use_keyed_state(line, cx, |_, cx| Follow {
        _updates: updater::observe(cx, |_, cx| cx.notify()),
    });
    let running = updater::is_running(cx);
    let (state, step) = update_view(
        &updater::installed_now(cx),
        &updater::phase(cx),
        asked,
        running,
    );
    if step == Some(UpdateStep::Check) && !asked && updater::in_place(cx) {
        // After this frame: a check changes what is being drawn.
        cx.defer(|cx| {
            if !cx.default_global::<Refusal>().asked {
                check(cx);
            }
        });
    }
    let reason = t(reason);
    let banner = match state {
        // Longer than one line of a narrow window.
        Some(state) => {
            let text = format!("{}. {state}", reason.trim_end_matches('.'));
            Banner::new(line, BannerTone::Warn, text).wrapped()
        }
        None => Banner::new(line, BannerTone::Warn, reason),
    };
    match step {
        Some(step) => banner.action(step.label(), move |_, _, cx| step.run(cx)),
        None => banner,
    }
}

/// How long the lists may stay unconfirmed before the app says so: most starts have read them long before. The automation
/// build says it at once, as its frames do not wait.
#[cfg(any(test, not(feature = "automation")))]
const UNCONFIRMED_AFTER: Duration = Duration::from_secs(10);
#[cfg(all(feature = "automation", not(test)))]
const UNCONFIRMED_AFTER: Duration = Duration::ZERO;

/// How far a window is with saying that its lists are not confirmed.
#[derive(Clone, Copy, PartialEq)]
enum Said {
    /// [`UNCONFIRMED_AFTER`] has not passed.
    NotYet,
    /// The next frame says it, and reads it out.
    Due,
    Yes,
}

/// The windows that show the lists of the last start, with the server that has not confirmed them.
#[derive(Default)]
struct Unconfirmed(HashMap<WindowId, (String, Said)>);

impl Global for Unconfirmed {}

/// The second line of the link banner. Each sentence stands only where it is true: with messages on the screen, where
/// this account may write by what is known of it, and never in a direct message, which waits for no server's lists.
fn second_line(ctx: &SlotCx, node: &str) -> String {
    let mut words = tf("nav.link.unconfirmed", &[("node", node)]);
    let state = &ctx.state;
    let read = |c| {
        let shown = state.timelines.get(&c).is_some_and(|t| !t.items.is_empty());
        shown
            && state.waits_for_the_lists(c)
            && composing::blocked_in(state, c, ctx.clock.now()).is_none()
    };
    if ctx.channel.is_some_and(read) {
        words.push(' ');
        words.push_str(t("nav.link.unconfirmedRead"));
    }
    words
}

/// Follows how long `ctx` shows lists that `node` has not confirmed: the second line, once that has lasted
/// [`UNCONFIRMED_AFTER`]. It is read out once, as it appears.
fn unconfirmed_line(
    ctx: &SlotCx,
    node: Option<&str>,
    window: &mut Window,
    cx: &mut App,
) -> Option<String> {
    let id = window.window_handle().window_id();
    let open: HashSet<WindowId> = cx.windows().iter().map(|w| w.window_id()).collect();
    let all = &mut cx.default_global::<Unconfirmed>().0;
    all.retain(|w, _| *w == id || open.contains(w));
    let Some(node) = node.filter(|_| ctx.state.lists_unconfirmed()) else {
        all.remove(&id);
        return None;
    };
    let known = all.get(&id).filter(|(of, _)| of == node).map(|(_, s)| *s);
    let said = known.unwrap_or(if UNCONFIRMED_AFTER.is_zero() {
        Said::Due
    } else {
        Said::NotYet
    });
    if known.is_none() {
        all.insert(id, (node.to_owned(), said));
    }
    match said {
        Said::NotYet if known.is_none() => {
            let node = node.to_owned();
            let timer = cx.background_executor().timer(UNCONFIRMED_AFTER);
            window
                .spawn(cx, async move |cx| {
                    timer.await;
                    let _ = cx.update(|window, cx| {
                        let all = &mut cx.default_global::<Unconfirmed>().0;
                        if let Some((of, said @ Said::NotYet)) = all.get_mut(&id)
                            && *of == node
                        {
                            *said = Said::Due;
                            window.refresh();
                        }
                    });
                })
                .detach();
            None
        }
        Said::NotYet => None,
        Said::Due => {
            let words = second_line(ctx, node);
            all.insert(id, (node.to_owned(), Said::Yes));
            announce_once_polite(words.clone(), window, cx);
            Some(words)
        }
        Said::Yes => Some(second_line(ctx, node)),
    }
}

/// The server whose answer sending in `ctx`'s channel waits for, once the link banner says so ([`unconfirmed_line`]).
pub fn sending_waits(ctx: &SlotCx, window: &Window, cx: &App) -> Option<String> {
    if !ctx.state.waits_for_the_lists(ctx.channel?) {
        return None;
    }
    let all = &cx.try_global::<Unconfirmed>()?.0;
    let (node, said) = all.get(&window.window_handle().window_id())?;
    (*said != Said::NotYet).then(|| node.clone())
}

/// What the banner slot shows for a state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BannerPlan {
    /// The link line: offline, or connecting to `node`.
    Link { status: LinkStatus, node: String },
    /// "Update Dilla to continue", then what the updater does ([`update_view`]).
    UpdateRequired,
    /// "This server needs a newer client", then the same.
    ClientTooOld,
    /// "This server needs an update before this app can connect. Ask its admin.", with no action.
    InstanceTooOld,
}

impl BannerPlan {
    /// The server refuses this version of the app.
    fn needs_update(&self) -> bool {
        matches!(self, Self::UpdateRequired | Self::ClientTooOld)
    }
}

/// The banner a state shows, if any. An online link, and any phase the shell is not drawn in, show none: an empty slot
/// takes no room.
pub fn plan(state: &AppState) -> Option<BannerPlan> {
    match state.account.phase {
        AccountPhase::VersionRefused { upgrade: true, .. } => Some(BannerPlan::UpdateRequired),
        AccountPhase::VersionRefused {
            upgrade: false,
            instance: true,
        } => Some(BannerPlan::InstanceTooOld),
        AccountPhase::VersionRefused {
            upgrade: false,
            instance: false,
        } => Some(BannerPlan::ClientTooOld),
        AccountPhase::Ready => {
            let status = match state.link() {
                ConnectionStatus::Online => return None,
                ConnectionStatus::Offline => LinkStatus::Offline,
                ConnectionStatus::Connecting => LinkStatus::Connecting,
            };
            Some(BannerPlan::Link {
                status,
                node: state
                    .diagnostics
                    .instance_name
                    .clone()
                    .unwrap_or_else(|| t("shell.status.unknown").to_owned()),
            })
        }
        _ => None,
    }
}

/// The slot's elements for `ctx`.
pub fn banners(ctx: &SlotCx, window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
    let plan = plan(&ctx.state);
    let refused = plan.as_ref().is_some_and(BannerPlan::needs_update);
    let asked = note_refusal(window.window_handle().window_id(), refused, cx);
    let node = match &plan {
        Some(BannerPlan::Link { node, .. }) => Some(node.as_str()),
        _ => None,
    };
    let second = unconfirmed_line(ctx, node, window, cx);
    let Some(plan) = plan else {
        return Vec::new();
    };
    vec![match plan {
        BannerPlan::Link { status, node } => tracked_box(
            "banner-link",
            LinkBanner::new(
                "banner-link-line",
                status,
                t("nav.link.offline"),
                tf("nav.link.connecting", &[("node", &node)]),
            )
            .second(second),
        )
        .into_any_element(),
        BannerPlan::UpdateRequired => tracked_box(
            "banner-update",
            update_banner("banner-update-line", "update.required", asked, window, cx),
        )
        .into_any_element(),
        BannerPlan::ClientTooOld => tracked_box(
            "banner-client-too-old",
            update_banner(
                "banner-client-too-old-line",
                "shell.banner.clientTooOld",
                asked,
                window,
                cx,
            ),
        )
        .into_any_element(),
        BannerPlan::InstanceTooOld => tracked_box(
            "banner-instance-too-old",
            Banner::new(
                "banner-instance-too-old-line",
                BannerTone::Warn,
                t("shell.banner.instanceTooOld"),
            ),
        )
        .into_any_element(),
    }]
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui::accesskit::Role;
    use gpui::{
        AppContext as _, Context, Entity, ParentElement as _, Render, Styled as _, TestAppContext,
        VisualTestContext, div,
    };

    use super::*;
    use crate::native::{NativeShell, QuitReason};
    use crate::screens::testing::Host;
    use crate::screens::user_settings::about::updates_now;

    fn state(phase: AccountPhase, status: ConnectionStatus) -> AppState {
        let mut s = AppState::default();
        s.account.phase = phase;
        s.connection.status = status;
        s
    }

    #[test]
    fn online_shows_nothing() {
        let s = state(AccountPhase::Ready, ConnectionStatus::Online);
        assert_eq!(plan(&s), None);
    }

    /// The lists shown are the last start's and the instance does not answer for the current ones: not online.
    #[test]
    fn kept_lists_are_not_shown_as_online() {
        let mut s = state(AccountPhase::Ready, ConnectionStatus::Online);
        s.communities.push(dilla_client::state::Community {
            id: dilla_client::state::CommunityId([1; 16]),
            name: "Allotment".into(),
            owner: dilla_client::state::UserId([2; 16]),
            policy_version: 1,
        });
        let shown = |s: &AppState| match plan(s) {
            Some(BannerPlan::Link { status, .. }) => Some(status),
            _ => None,
        };
        assert_eq!(shown(&s), Some(LinkStatus::Connecting));
        s.communities_loaded = true;
        assert_eq!(shown(&s), None);
    }

    #[test]
    fn offline_and_connecting_show_the_link_line() {
        let mut s = state(AccountPhase::Ready, ConnectionStatus::Offline);
        s.diagnostics.instance_name = Some("dilla.test".into());
        assert_eq!(
            plan(&s),
            Some(BannerPlan::Link {
                status: LinkStatus::Offline,
                node: "dilla.test".into()
            })
        );
        s.connection.status = ConnectionStatus::Connecting;
        s.diagnostics.instance_name = None;
        assert_eq!(
            plan(&s),
            Some(BannerPlan::Link {
                status: LinkStatus::Connecting,
                node: "–".into()
            })
        );
    }

    #[test]
    fn a_refusal_replaces_the_link_line() {
        let upgrade = state(
            AccountPhase::VersionRefused {
                upgrade: true,
                instance: false,
            },
            ConnectionStatus::Offline,
        );
        assert_eq!(plan(&upgrade), Some(BannerPlan::UpdateRequired));
        let plain = state(
            AccountPhase::VersionRefused {
                upgrade: false,
                instance: false,
            },
            ConnectionStatus::Offline,
        );
        assert_eq!(plan(&plain), Some(BannerPlan::ClientTooOld));
    }

    #[test]
    fn an_older_instance_says_so_without_reload() {
        let older = state(
            AccountPhase::VersionRefused {
                upgrade: false,
                instance: true,
            },
            ConnectionStatus::Offline,
        );
        assert_eq!(plan(&older), Some(BannerPlan::InstanceTooOld));
        let newer_client_needed = state(
            AccountPhase::VersionRefused {
                upgrade: false,
                instance: false,
            },
            ConnectionStatus::Offline,
        );
        assert_eq!(plan(&newer_client_needed), Some(BannerPlan::ClientTooOld));
    }

    #[test]
    fn phases_the_shell_is_not_drawn_in_show_nothing() {
        for phase in [
            AccountPhase::Loading,
            AccountPhase::FactorSetup,
            AccountPhase::Revoked,
            AccountPhase::Failed,
        ] {
            assert_eq!(
                plan(&state(phase, ConnectionStatus::Offline)),
                None,
                "{phase:?}"
            );
        }
    }

    #[test]
    fn the_press_message_keys_exist_in_strings() {
        for key in [
            "update.required",
            "update.requiredAction",
            "update.requiredUnavailable",
            "shell.banner.clientTooOld",
        ] {
            assert!(crate::strings::try_t(key).is_some(), "{key}");
        }
    }

    fn self_updating() -> Installed {
        Installed::SelfUpdating {
            staging: "/tmp".into(),
        }
    }

    fn available(package_manager: bool) -> Phase {
        Phase::Available {
            version: "9.9.9".into(),
            tag: "desktop-v9.9.9".into(),
            package_manager,
        }
    }

    fn ready() -> Phase {
        Phase::Ready {
            version: "9.9.9".into(),
        }
    }

    const FAILED: Phase = Phase::Failed {
        message: "desktop.update.error.network",
    };

    #[test]
    fn each_kind_of_copy_gets_its_own_step() {
        use UpdateStep::*;
        let release = || Some(ReleasePage("desktop-v9.9.9".into()));
        let version = |key| Some(tf(key, &[("version", "9.9.9")]));
        let say = |key: &str| Some(t(key).to_owned());
        let checking = || (say("settingsRedesign.about.phase.checking"), None);
        // A copy from a package is told what every other one is: there is no repository to update it from.
        for installed in [
            self_updating(),
            Installed::Manual,
            Installed::PackageManager,
        ] {
            let packaged = installed == Installed::PackageManager;
            let answered = [
                (Phase::Idle, say("update.requiredUnavailable"), Some(Check)),
                (FAILED, say("desktop.update.error.network"), Some(Check)),
                (
                    ready(),
                    version("settingsRedesign.about.phase.ready"),
                    Some(Restart),
                ),
                // A copy that replaces itself too, where this user cannot write.
                (
                    available(packaged),
                    version("settingsRedesign.about.phase.availableDownload"),
                    release(),
                ),
            ];
            for (phase, text, step) in answered {
                let view = |asked, running| update_view(&installed, &phase, asked, running);
                assert_eq!(view(true, false), (text, step), "{installed:?} {phase:?}");
                // What an older check found is not offered, nor while the new one runs.
                assert_eq!(view(false, false), (None, Some(Check)), "{phase:?}");
                assert_eq!(view(true, true), checking(), "{phase:?}");
                assert_eq!(view(false, true), checking(), "{phase:?}");
            }
            for asked in [false, true] {
                let view = |phase| update_view(&installed, &phase, asked, true);
                assert_eq!(view(Phase::Checking), checking());
                let downloading = say("settingsRedesign.about.phase.downloading");
                assert_eq!(view(Phase::Downloading), (downloading, None));
            }
        }
        for (phase, asked) in [(Phase::Idle, false), (Phase::Idle, true), (FAILED, true)] {
            let view = |installed| update_view(&installed, &phase, asked, false);
            assert_eq!(
                view(Installed::Store),
                (
                    say("desktop.update.store"),
                    updater::store_listed().then_some(StorePage)
                )
            );
            assert_eq!(
                view(Installed::MovedToStore),
                (say("desktop.update.moved.title"), Some(MovedToStore))
            );
        }
        let labels = [Check, Restart, release().unwrap(), StorePage, MovedToStore];
        assert_eq!(
            labels.map(|s| s.label()),
            [
                "Update",
                "Restart to update",
                "Open the release page",
                "Update",
                "Get Dilla from the Microsoft Store"
            ]
        );
    }

    // ---- drawn ----

    struct Shell(Arc<AppState>);

    impl Render for Shell {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let ctx = SlotCx {
                state: self.0.clone(),
                ..SlotCx::default()
            };
            div().size_full().children(banners(&ctx, window, cx))
        }
    }

    const TOO_OLD: AccountPhase = AccountPhase::VersionRefused {
        upgrade: false,
        instance: false,
    };
    const UPGRADE: AccountPhase = AccountPhase::VersionRefused {
        upgrade: true,
        instance: false,
    };

    /// A window over an account in `phase`, in a cached view as the app's: only what notifies it draws it again.
    fn window_in(
        phase: AccountPhase,
        cx: &mut TestAppContext,
    ) -> (Entity<Shell>, &mut VisualTestContext) {
        cx.update(crate::install);
        let shell = cx.new(|_| Shell(Arc::new(state(phase, ConnectionStatus::Offline))));
        let root = shell.clone();
        let (_, vcx) = cx.add_window_view(|_, _| Host(root));
        vcx.update(|window, _| {
            window.activate_a11y_for_test();
            window.refresh();
        });
        vcx.run_until_parked();
        (shell, vcx)
    }

    /// What the banner says and what its button does, as a screen reader finds them.
    fn drawn(vcx: &mut VisualTestContext) -> (String, Option<String>) {
        vcx.update(|window, _| {
            let tree = window.a11y_tree_update().expect("accessibility is on");
            let label = |role| {
                let mut of = tree.nodes.iter().filter(|(_, n)| n.role() == role);
                let node = of.next().map(|(_, n)| n);
                assert!(of.next().is_none(), "one {role:?}");
                node.and_then(|n| n.label().or(n.value()).map(str::to_owned))
            };
            (
                label(Role::Paragraph).unwrap_or_default(),
                label(Role::Button),
            )
        })
    }

    /// "Update Dilla to continue", then `key`'s words.
    fn says(vcx: &mut VisualTestContext, key: &str, button: Option<&str>) {
        let text = format!("Update Dilla to continue. {}", t(key));
        assert_eq!(drawn(vcx), (text, button.map(|b| t(b).to_owned())));
    }

    fn move_to(vcx: &mut VisualTestContext, phase: Phase) {
        vcx.update(|_, cx| updater::set_phase_for_test(phase, None, cx));
        vcx.run_until_parked();
    }

    fn press(vcx: &mut VisualTestContext, id: &'static str) {
        let button = vcx.debug_bounds(id).expect("the button is drawn");
        vcx.simulate_click(button.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    }

    const UPDATE: Option<&str> = Some("update.requiredAction");

    /// The lists of the last start are called unconfirmed after ten seconds, not before, and read out once. What may be
    /// read and that sending waits is said only of a server's channel whose messages are shown.
    #[gpui::test]
    fn lists_that_stay_unconfirmed_are_said_to_be(cx: &mut TestAppContext) {
        use crate::screens::composer::own_post as post;
        use dilla_client::state::dms::DmSummary;
        use dilla_client::state::{ChannelGroupState, ChannelId, Community, CommunityId, UserId};
        use dilla_desktop_ui::a11y::{announcement_seq, last_announcement};
        let (shell, vcx) = window_in(AccountPhase::Ready, cx);
        let channel = ChannelId([3; 16]);
        let set = |vcx: &mut VisualTestContext, change: &dyn Fn(&mut AppState)| {
            shell.update(vcx, |s, cx| {
                change(Arc::make_mut(&mut s.0));
                cx.notify();
            });
            vcx.run_until_parked();
        };
        let wait = |vcx: &mut VisualTestContext, secs| {
            vcx.executor().advance_clock(Duration::from_secs(secs));
            vcx.run_until_parked();
        };
        let waits = |vcx: &mut VisualTestContext, channel| {
            let state = shell.read_with(vcx, |s, _| s.0.clone());
            let ctx = SlotCx {
                state,
                channel,
                ..SlotCx::default()
            };
            vcx.update(|window, cx| (sending_waits(&ctx, window, cx), second_line(&ctx, "home")))
        };
        set(vcx, &|s| {
            s.connection.status = ConnectionStatus::Online;
            s.diagnostics.instance_name = Some("home".into());
            s.communities.push(Community {
                id: CommunityId([1; 16]),
                name: "Allotment".into(),
                owner: UserId([2; 16]),
                policy_version: 1,
            });
            s.channels.push(dilla_client::state::Channel {
                id: channel,
                community_id: CommunityId([1; 16]),
                kind: 0,
                mode: 0,
                name: "general".into(),
                topic: String::new(),
                parent_id: None,
                position: 0,
                slowmode: 0,
                text_group_id: None,
                group: ChannelGroupState::Active,
                private: false,
            });
        });
        wait(vcx, 9);
        assert_eq!(drawn(vcx).0, "");
        assert_eq!(waits(vcx, Some(channel)).0, None);
        wait(vcx, 2);
        let line =
            "Showing the last known servers and channels. home has not confirmed them.".to_owned();
        assert_eq!(drawn(vcx).0, line);
        let heard = |vcx: &mut VisualTestContext| {
            vcx.update(|window, cx| (last_announcement(window, cx), announcement_seq(window, cx)))
        };
        let once = heard(vcx);
        assert_eq!(once.0.as_deref(), Some(line.as_str()));
        set(vcx, &|_| ());
        assert_eq!(heard(vcx), once, "not again");
        // The field of a server's channel. The sentence only with messages on the screen, and where one may write.
        assert_eq!(waits(vcx, None).0, None);
        assert_eq!(
            waits(vcx, Some(channel)),
            (Some("home".into()), line.clone())
        );
        let shown = |s: &mut AppState, items| {
            let shown = dilla_client::state::Timeline {
                channel_id: channel,
                group: ChannelGroupState::Active,
                items,
                has_earlier: false,
            };
            s.timelines.insert(channel, shown);
        };
        set(vcx, &|s| shown(s, Vec::new()));
        assert_eq!(waits(vcx, Some(channel)).1, line, "nothing to read");
        set(vcx, &|s| shown(s, vec![post(s, 1)]));
        let both = format!("{line} You can read; sending waits.");
        assert_eq!(waits(vcx, Some(channel)).1, both);
        set(vcx, &|s| s.channels[0].mode = 1);
        assert_eq!(waits(vcx, Some(channel)).1, line, "only to read");
        set(vcx, &|s| s.channels[0].mode = 0);
        assert_eq!(waits(vcx, Some(channel)).1, both);
        // A direct message is sent meanwhile.
        set(vcx, &|s| {
            s.dms.list = Some(vec![DmSummary {
                id: channel,
                kind: 0,
                members: Vec::new(),
                deleted: Vec::new(),
                group: ChannelGroupState::Active,
            }]);
        });
        assert_eq!(waits(vcx, Some(channel)), (None, line));
        set(vcx, &|s| s.communities_loaded = true);
        assert_eq!(drawn(vcx).0, "");
        assert_eq!(waits(vcx, Some(channel)).0, None);
    }

    /// The app looked an hour ago and found nothing. That is no answer to a server that wants a newer version now.
    #[gpui::test]
    fn an_old_check_is_no_answer_to_a_new_refusal(cx: &mut TestAppContext) {
        cx.update(|cx| {
            updater::install_for_test(self_updating(), Phase::Idle, cx);
            updater::set_phase_for_test(Phase::Idle, Some(1), cx);
        });
        let (_, vcx) = window_in(UPGRADE, cx);
        // It asks again, and that answer counts.
        says(vcx, "settingsRedesign.about.phase.checking", None);
        move_to(vcx, Phase::Idle);
        says(vcx, "update.requiredUnavailable", UPDATE);
    }

    /// Nor is an update it found: this server may want a newer one still. The ready one is offered again when the new check
    /// found nothing else.
    #[gpui::test]
    fn an_update_found_before_the_refusal_is_looked_for_again(cx: &mut TestAppContext) {
        for (old, offered) in [
            (ready(), "Restart to update"),
            (available(true), "Open the release page"),
        ] {
            cx.update(|cx| updater::install_for_test(self_updating(), old.clone(), cx));
            let (_, vcx) = window_in(UPGRADE, cx);
            says(vcx, "settingsRedesign.about.phase.checking", None);
            assert!(vcx.update(|_, cx| updater::is_running(cx)));
            move_to(vcx, old);
            assert_eq!(drawn(vcx).1.as_deref(), Some(offered));
            vcx.update(|window, _| window.remove_window());
            vcx.run_until_parked();
        }
    }

    /// A check that finds nothing newer is no "up to date" while a server refuses this version: not in the notification
    /// after "Check for updates", and not in About.
    #[gpui::test]
    fn a_refused_app_is_never_up_to_date(cx: &mut TestAppContext) {
        // Without one the platform shows no notification.
        cx.update(|cx| cx.set_app_identity("dilla.test", "Dilla"));
        cx.update(|cx| updater::install_for_test(self_updating(), Phase::Idle, cx));
        let (shell, vcx) = window_in(UPGRADE, cx);
        let ended = |vcx: &mut VisualTestContext| {
            vcx.update(|_, cx| updater::end_check_for_test(cx));
            vcx.run_until_parked();
            vcx.update(|_, cx| updates_now(cx))
        };
        let none_ready = t("update.requiredUnavailable");
        assert_eq!(ended(vcx), none_ready);
        assert!(vcx.shown_system_notifications().is_empty(), "nobody asked");
        vcx.update(|_, cx| updater::start_check(true, cx));
        assert_eq!(ended(vcx), none_ready);
        let titles = |vcx: &mut VisualTestContext| {
            let shown = vcx.shown_system_notifications();
            shown
                .into_iter()
                .map(|n| n.title.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(titles(vcx), [none_ready]);
        // Taken again, it is up to date.
        shell.update(vcx, |s, cx| {
            s.0 = Arc::new(state(AccountPhase::Ready, ConnectionStatus::Online));
            cx.notify();
        });
        vcx.run_until_parked();
        vcx.update(|_, cx| updater::start_check(true, cx));
        assert!(ended(vcx).starts_with("Dilla is up to date."));
        assert_eq!(titles(vcx).last().unwrap(), "Dilla is up to date.");
    }

    /// The reason and the longest state, in a window of 900 px and in the narrowest one: no word is cut off.
    #[gpui::test]
    fn a_long_banner_wraps(cx: &mut TestAppContext) {
        cx.update(|cx| updater::install_for_test(self_updating(), Phase::Idle, cx));
        let (_, vcx) = window_in(TOO_OLD, cx);
        move_to(vcx, available(false));
        let window = vcx.update(|window, _| window.viewport_size());
        let heights = [900.0, 360.0].map(|width| {
            vcx.simulate_resize(gpui::size(gpui::px(width), window.height));
            vcx.run_until_parked();
            let text = vcx
                .debug_bounds("banner-client-too-old-line-text")
                .expect("the text is drawn");
            let button = vcx
                .debug_bounds("banner-client-too-old-line-action")
                .expect("the button is drawn");
            assert!(text.right() <= button.left(), "{width}: beside the button");
            assert!(
                button.right() <= gpui::px(width),
                "{width}: inside the window"
            );
            text.size.height
        });
        assert!(heights[1] > heights[0], "the narrow one has more lines");
    }

    #[gpui::test]
    fn the_refusal_checks_once_by_itself(cx: &mut TestAppContext) {
        cx.update(|cx| updater::install_for_test(self_updating(), Phase::Idle, cx));
        let (shell, vcx) = window_in(UPGRADE, cx);
        let checking = |vcx: &mut VisualTestContext| {
            let (phase, manual) =
                vcx.update(|_, cx| (updater::phase(cx), updater::check_is_manual_for_test(cx)));
            // A manual check ends with a notification.
            assert!(!manual);
            phase == Phase::Checking
        };
        assert!(checking(vcx));
        move_to(vcx, Phase::Idle);
        for _ in 0..2 {
            shell.update(vcx, |_, cx| cx.notify());
            vcx.run_until_parked();
            assert!(!checking(vcx), "one check, however often it is drawn");
        }
        press(vcx, "banner-update-line-action");
        assert!(checking(vcx), "Update checks again");
        move_to(vcx, FAILED);
        says(vcx, "desktop.update.error.network", UPDATE);

        // The server took the client, and refuses it again later: a new refusal.
        let mut turn = |phase| {
            shell.update(vcx, |s, cx| {
                s.0 = Arc::new(state(phase, ConnectionStatus::Online));
                cx.notify();
            });
            vcx.run_until_parked();
            checking(vcx)
        };
        assert!(!turn(AccountPhase::Ready));
        assert!(turn(UPGRADE));
    }

    #[gpui::test]
    fn the_banner_follows_the_updater(cx: &mut TestAppContext) {
        cx.update(|cx| updater::install_for_test(self_updating(), Phase::Idle, cx));
        let (_, vcx) = window_in(UPGRADE, cx);
        move_to(vcx, Phase::Downloading);
        says(vcx, "settingsRedesign.about.phase.downloading", None);
        move_to(vcx, ready());
        assert_eq!(
            drawn(vcx),
            (
                "Update Dilla to continue. Dilla 9.9.9 is ready. Restart to update.".to_owned(),
                Some("Restart to update".to_owned())
            )
        );
        press(vcx, "banner-update-line-action");
        let reason = vcx.update(|_, cx| NativeShell::quit_reason(cx));
        assert_eq!(reason, Some(QuitReason::UpdateRestart));
    }

    #[gpui::test]
    fn a_client_too_old_updates_and_does_not_reload(cx: &mut TestAppContext) {
        // Before the first check (a fixture has no updater at all), and with nothing that could answer the press.
        let reason = "This server needs a newer client. Update the app.";
        let (_, vcx) = window_in(TOO_OLD, cx);
        let alone = (reason.to_owned(), Some("Update".to_owned()));
        assert_eq!(drawn(vcx), alone);
        press(vcx, "banner-client-too-old-line-action");
        assert_eq!(drawn(vcx), alone);
        // With an updater it is the same as any other refusal, and the reason stays.
        let says = |vcx: &mut VisualTestContext, key: &str, button: Option<&str>| {
            let text = format!("{reason} {}", t(key));
            assert_eq!(drawn(vcx), (text, button.map(|b| t(b).to_owned())));
        };
        vcx.update(|_, cx| updater::install_for_test(self_updating(), Phase::Idle, cx));
        vcx.run_until_parked();
        says(vcx, "settingsRedesign.about.phase.checking", None);
        move_to(vcx, Phase::Idle);
        says(vcx, "update.requiredUnavailable", UPDATE);
        press(vcx, "banner-client-too-old-line-action");
        says(vcx, "settingsRedesign.about.phase.checking", None);
    }

    /// The steps that leave the app open their page.
    #[gpui::test]
    fn the_pages_open(cx: &mut TestAppContext) {
        let store = crate::native::packaging::identity().store_page();
        let release = "https://github.com/dilla-chat/dilla/releases/tag/desktop-v9.9.9";
        for (step, page) in [
            (UpdateStep::StorePage, store.as_str()),
            (UpdateStep::MovedToStore, store.as_str()),
            (UpdateStep::ReleasePage("desktop-v9.9.9".into()), release),
        ] {
            cx.update(|cx| step.run(cx));
            assert_eq!(cx.opened_url().as_deref(), Some(page), "{step:?}");
        }
    }
}
