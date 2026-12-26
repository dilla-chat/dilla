//! Settings -> Sync (Part C wave 2, Task 10; part of Devices & sync since the settings redesign) and the one-time prompt
//! over the shell to turn sync on.
//!
//! The section draws from the app state (`AppState::account.sync`, ruling R22), never by polling:
//!
//! Since the settings redesign it is the Sync group of Devices & sync ([`UserSettings::sync_group`]): a "Sync" row with
//! an On or Off tag ([`tag_of`]) whose hint starts with the status sentence ([`hint_of`]), and History backup with its
//! usage as the row's value.
//!
//! - off: "Sync is off on this device." and **Turn on sync**, which opens the shared recovery-key dialog
//!   ([`UserSettings::recovery_key_dialog`]). The key typed is read into `Zeroizing` only when it is confirmed and handed to
//!   `Sync::turn_on`; a refusal is said in the dialog (a wrong key, or one of the wrong length, at the field; anything
//!   else in its banner by its code) and sync stays off. Closing empties the field.
//! - on: when it last synced (or that it is syncing, or that the last pass did not finish) and **Sync now**.
//!
//! The prompt ([`banner`]) shows while this device is known not to sync, until it is dismissed: the dismissal is kept in
//! this instance's prefs on this device ([`BANNER_DISMISSED`]) and never syncs.
//!
//! Nothing here logs the key, a setting or an id.

use std::rc::Rc;
use std::time::UNIX_EPOCH;

use gpui::{AnyElement, App, Context, InteractiveElement, IntoElement, ParentElement, Window, div};
use zeroize::Zeroizing;

use dilla_client::features::sync::SyncError;
use dilla_client::prefs::Prefs;
use dilla_client::state::account::{SyncState, SyncStatus};
use dilla_client::state::restore::ArchiveUsage;
use dilla_desktop_ui::a11y::{Accessible, Role};
use dilla_desktop_ui::components::banner::{Banner, BannerTone};
use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::components::settings::group::SettingsGroup;
use dilla_desktop_ui::components::settings::row::SettingsRow;
use dilla_desktop_ui::components::tag::TagTone;
use dilla_desktop_ui::text::{line, root_line_height};
use dilla_desktop_ui::tokens::{color, text};

use super::devices::time_ago;
use super::section::{KeyDialog, ProfileCall, SettingsDialog, UserSettings};
use crate::screens::attachments::ui::format_size;
use crate::slots::SlotCx;
use crate::strings::{t, tf};
use crate::tracked_box;

/// The prefs key (this instance's prefs, on this device) that keeps the prompt dismissed.
pub const BANNER_DISMISSED: &str = "sync.bannerDismissed";

/// What the section's one button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncAction {
    /// Sync is off: ask for the recovery key.
    TurnOn,
    /// Sync is on: an upload pass now. `busy` while a pass runs (the button is held back).
    SyncNow { busy: bool },
}

/// The section's button for `sync`.
pub fn action_of(sync: &SyncState) -> SyncAction {
    match sync.status {
        SyncStatus::Off => SyncAction::TurnOn,
        SyncStatus::Syncing => SyncAction::SyncNow { busy: true },
        SyncStatus::Idle { .. } | SyncStatus::Failed(_) => SyncAction::SyncNow { busy: false },
    }
}

/// The section's status line at `now` (unix seconds): off, when it last synced, syncing, or that it will try again.
pub fn line_of(sync: &SyncState, now: u64) -> String {
    match &sync.status {
        SyncStatus::Off => t("sync.off").to_owned(),
        SyncStatus::Idle { last } => {
            let last = last.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
            tf("sync.on", &[("when", &time_ago(last, now))])
        }
        SyncStatus::Syncing => t("sync.syncing").to_owned(),
        SyncStatus::Failed(_) => t("sync.failed").to_owned(),
    }
}

/// The Sync row's tag: "On" (`--ok`) while this device syncs, else "Off" (neutral). Follows the row's button
/// ([`action_of`]): a pass that failed or runs is still on.
pub fn tag_of(sync: &SyncState) -> (&'static str, TagTone) {
    match action_of(sync) {
        SyncAction::TurnOn => (t("settingsRedesign.sync.off"), TagTone::Neutral),
        SyncAction::SyncNow { .. } => (t("settingsRedesign.sync.on"), TagTone::Ok),
    }
}

/// The Sync row's hint (README §5, the status moves here): on, the status sentence ([`line_of`]) then what sync does
/// ("Synced 2 minutes ago. Your settings … follow you to your other devices."); off, only "Your settings … stay on this
/// device." (the prototype and states.html: the Off tag says it is off).
pub fn hint_of(sync: &SyncState, now: u64) -> String {
    let rest = match action_of(sync) {
        SyncAction::TurnOn => return t("settingsRedesign.sync.offHint").to_owned(),
        SyncAction::SyncNow { .. } => t("sync.intro"),
    };
    let status = line_of(sync, now);
    // "Synced 2 minutes ago" has no stop of its own; "Syncing…" and the others end theirs.
    let stop = if status.ends_with(['.', '…']) {
        ""
    } else {
        "."
    };
    format!("{status}{stop} {rest}")
}

/// Whether the History backup row shows: only while sync is on for this device (the page's own on/off, `action_of`), as
/// a device without sync never uploads to the archive (R64).
pub fn archive_row_shown(sync: &SyncState) -> bool {
    !matches!(action_of(sync), SyncAction::TurnOn)
}

/// The History backup row's usage line: "{used} of {quota} used", only when both are known (the quota is told by the
/// instance only once it refused an upload; there is no line with the use alone).
pub fn archive_line(usage: Option<ArchiveUsage>) -> Option<String> {
    let ArchiveUsage {
        used,
        quota: Some(quota),
    } = usage?
    else {
        return None;
    };
    Some(tf(
        "sync.archiveUsage",
        &[("used", &format_size(used)), ("quota", &format_size(quota))],
    ))
}

/// Whether the prompt to turn sync on shows: this device is known not to sync, and it was never dismissed here. A window
/// without a client (`prefs` none, a fixture's) shows none.
pub fn banner_shown(sync: &SyncState, prefs: Option<&Prefs>) -> bool {
    let Some(prefs) = prefs else {
        return false;
    };
    sync.is_off() && prefs.get::<bool>(BANNER_DISMISSED) != Some(true)
}

/// The prompt is dismissed on this device for good.
pub fn dismiss_banner(prefs: &Prefs) {
    if let Err(e) = prefs.set(BANNER_DISMISSED, &true) {
        log::warn!("sync: the prompt's dismissal was not kept ({})", e.code());
    }
}

/// What the prompt's Turn on sync runs: the shell opens Settings -> Sync.
pub type OpenSync = Rc<dyn Fn(&mut Window, &mut App)>;

/// The prompt over the shell ([`banner_shown`]): **Turn on sync** runs `open` (the shell opens Settings -> Sync), **Not
/// now** dismisses it here for good and hands the focus back to the composer.
pub fn banner(ctx: &SlotCx, open: OpenSync) -> Option<AnyElement> {
    banner_for(
        &ctx.state.account.sync,
        ctx.client.as_ref().map(|c| c.prefs()),
        ctx.composer.clone(),
        open,
    )
}

/// Where the prompt's Turn on sync takes the person: Settings -> Devices & sync (its Sync rows, the settings redesign).
pub fn open_route() -> crate::router::Route {
    open_target().0
}

/// [`open_route`] with the anchor of its Sync group (`/settings/sync`, ruling R6): the settings open there, scrolled to
/// and focused (plan 2026-12-17 Task 6).
pub fn open_target() -> (crate::router::Route, Option<&'static str>) {
    crate::router::Route::parse_with_anchor("/settings/sync")
}

/// [`banner`] for this device's sync state and instance prefs (`None`: no client) and the composer to hand the focus to.
pub fn banner_for(
    sync: &SyncState,
    prefs: Option<Prefs>,
    composer: Option<gpui::FocusHandle>,
    open: OpenSync,
) -> Option<AnyElement> {
    if !banner_shown(sync, prefs.as_ref()) {
        return None;
    }
    let prefs = prefs?;
    Some(
        tracked_box(
            "banner-sync",
            Banner::new("banner-sync-line", BannerTone::Info, t("sync.banner"))
                .secondary_action(t("sync.bannerDismiss"), move |_, window, cx| {
                    dismiss_banner(&prefs);
                    if let Some(composer) = &composer {
                        window.focus(composer, cx);
                    }
                    cx.refresh_windows();
                })
                .action(t("sync.turnOn"), move |_, window, cx| open(window, cx)),
        )
        .into_any_element(),
    )
}

impl UserSettings {
    /// The Sync group of Devices & sync (README §5): the "Sync" row with its On or Off tag, the status sentence in its hint
    /// and the same button as before (Turn on sync opens the recovery-key dialog; Sync now runs a pass); while sync is on,
    /// History backup with its usage as the row's value; the footnote of what stays on this device.
    pub(super) fn sync_group(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let sync = self.ctx.state.account.sync.clone();
        let this = cx.entity();
        let button = match action_of(&sync) {
            SyncAction::TurnOn => Button::new("sync-turn-on", t("sync.turnOn"))
                .variant(ButtonVariant::Accent)
                .size(ButtonSize::SettingsRow)
                .on_click(move |_, window, cx| {
                    this.update(cx, |v, cx| {
                        v.open_dialog(SettingsDialog::SyncKey, window, cx)
                    });
                }),
            SyncAction::SyncNow { busy } => Button::new("sync-now", t("sync.now"))
                .size(ButtonSize::SettingsRow)
                .blocked(busy)
                .on_click(move |_, _, cx| {
                    this.update(cx, |v, cx| v.sync_now(cx));
                }),
        };
        let (tag, tone) = tag_of(&sync);
        let mut rows = vec![
            SettingsRow::new("sync-status-row", t("settingsRedesign.sync.label"))
                .tag(tag)
                .tag_tone(tone)
                .hint(hint_of(&sync, self.ctx.clock.now()))
                .child(button)
                .into_any_element(),
        ];
        if archive_row_shown(&sync) {
            let mut archive = SettingsRow::new("sync-archive-row", t("sync.archive"))
                .hint(t("sync.archiveIntro"));
            if let Some(usage) = archive_line(self.ctx.state.archive_usage) {
                // The row's value (`.val`: 12 `--fg-strong`), read as its own text.
                archive = archive.child(
                    div()
                        .id("sync-archive-usage")
                        .a11y(Role::Label, usage.clone())
                        .child(line(
                            usage,
                            text::UI,
                            root_line_height(text::UI),
                            color::FG_STRONG,
                        )),
                );
            }
            rows.push(crate::screens::settings_reveal::anchored(
                "sync-archive",
                archive,
            ));
        }
        SettingsGroup::new("devices-sync", t("settingsRedesign.devices.group.sync"))
            .card(rows)
            .footnote(t("sync.perDevice"))
            .into_any_element()
    }

    /// The turn-on dialog: the shared recovery-key dialog, open while [`SettingsDialog::SyncKey`] is.
    pub(super) fn sync_dialog(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        self.recovery_key_dialog(
            window,
            KeyDialog {
                ids: [
                    "sync-key-dialog",
                    "sync-key",
                    "sync-key-banner",
                    "sync-key-confirm",
                ],
                open: self.dialog == Some(SettingsDialog::SyncKey),
                subject: None,
                title: t("sync.turnOn"),
                body: t("sync.keyPrompt"),
                confirm: t("sync.turnOn"),
                variant: ButtonVariant::Accent,
            },
            cx,
        )
    }

    /// Sync now: `client.sync().sync_now()` (through [`UserSettings::call`], which a test window records).
    fn sync_now(&self, cx: &App) {
        let _ = self.call(ProfileCall::SyncNow, cx);
    }

    /// The turn-on dialog's confirm: the key typed goes to `Sync::turn_on` from a `Zeroizing` copy, never to a log.
    pub(super) fn confirm_sync_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.key_entry.submit() {
            cx.notify();
            return;
        }
        let Some(client) = self.ctx.client.clone() else {
            self.key_entry.refused("E_NETWORK");
            self.read_out_refusal(window, cx);
            cx.notify();
            return;
        };
        let key = Zeroizing::new(self.key.read(cx).value().to_string());
        let rx = dilla_client::waited(|| client.sync().turn_on(&key));
        drop(key);
        cx.spawn_in(window, async move |this, cx| {
            let r = rx.await.map_err(|_| ());
            let _ = this.update_in(cx, |this, window, cx| this.sync_turned_on(r, window, cx));
        })
        .detach();
        cx.notify();
    }

    /// `Sync::turn_on` answered: on, the dialog closes (its field emptied); a refusal is said in the dialog and sync stays
    /// off. `Err(())`: the client went away first.
    pub(super) fn sync_turned_on(
        &mut self,
        r: Result<Result<(), SyncError>, ()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.key_entry.busy = false;
        match r {
            Ok(Ok(())) => self.close_dialog(window, cx),
            Ok(Err(e)) => self.key_entry.refused(&e.to_string()),
            Err(()) => self.key_entry.refused("E_STOPPED"),
        }
        self.read_out_refusal(window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn state(status: SyncStatus) -> SyncState {
        SyncState {
            status,
            checked: true,
        }
    }

    /// While sync is off the section offers to turn it on and says it is off; once on, it says when it last synced (or
    /// that it is syncing, or will try again) and offers Sync now, held back while a pass runs.
    #[test]
    fn the_section_offers_turn_on_while_off() {
        let now = 1_000_000;
        let off = state(SyncStatus::Off);
        assert_eq!(action_of(&off), SyncAction::TurnOn);
        assert_eq!(line_of(&off, now), "Sync is off on this device.");
        let idle = state(SyncStatus::Idle {
            last: UNIX_EPOCH + Duration::from_secs(now - 5 * 60),
        });
        assert_eq!(action_of(&idle), SyncAction::SyncNow { busy: false });
        assert_eq!(line_of(&idle, now), "Synced 5 minutes ago");
        let syncing = state(SyncStatus::Syncing);
        assert_eq!(action_of(&syncing), SyncAction::SyncNow { busy: true });
        assert_eq!(line_of(&syncing, now), "Syncing…");
        let failed = state(SyncStatus::Failed("E_NETWORK".into()));
        assert_eq!(action_of(&failed), SyncAction::SyncNow { busy: false });
        assert_eq!(
            line_of(&failed, now),
            "Sync didn’t finish. It’ll try again."
        );
        assert!(
            !line_of(&failed, now).contains("E_NETWORK"),
            "no code in the line"
        );
    }

    /// A device without sync never uploads to the archive, so the History backup row shows only while sync is on.
    #[test]
    fn the_history_backup_row_shows_only_with_sync_on() {
        assert!(!archive_row_shown(&state(SyncStatus::Off)));
        assert!(archive_row_shown(&state(SyncStatus::Syncing)));
        assert!(archive_row_shown(&state(SyncStatus::Failed(
            "E_NETWORK".into()
        ))));
        assert!(archive_row_shown(&state(SyncStatus::Idle {
            last: UNIX_EPOCH
        })));
    }

    /// The History backup row says how full the archive is only when the use and the quota are both known.
    #[test]
    fn the_archive_row_shows_usage_only_when_known() {
        assert_eq!(archive_line(None), None);
        assert_eq!(
            archive_line(Some(ArchiveUsage {
                used: 1_048_576,
                quota: None
            })),
            None,
            "no line for the use alone"
        );
        assert_eq!(
            archive_line(Some(ArchiveUsage {
                used: 2 * 1_048_576,
                quota: Some(100 * 1_048_576)
            }))
            .as_deref(),
            Some("2.0 MB of 100 MB used")
        );
    }

    /// The turn-on dialog: a wrong key is said at the field and the dialog stays open with sync off; a key of the wrong
    /// length likewise; any other refusal is the dialog's banner by its code. Closing empties the field.
    #[gpui::test]
    fn a_wrong_key_shows_the_reason_in_the_dialog(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let (view, vcx) = cx.add_window_view(|window, cx| {
            let mut v = UserSettings::new(window, cx);
            v.which = crate::router::UserSection::Devices;
            v
        });
        view.update_in(vcx, |v, window, cx| {
            v.open_dialog(SettingsDialog::SyncKey, window, cx);
            v.key
                .update(cx, |s, cx| s.set_value("A".repeat(52), window, cx));
            v.key_entry.typed(&"A".repeat(52));
            assert!(v.key_entry.submit());
            v.sync_turned_on(Ok(Err(SyncError::WrongKey)), window, cx);
        });
        view.read_with(vcx, |v, _| {
            assert_eq!(v.dialog, Some(SettingsDialog::SyncKey), "still open");
            assert!(!v.key_entry.busy);
            assert_eq!(v.key_entry.field_error, Some("devices.error.wrongKey"));
            assert_eq!(
                t(v.key_entry.field_error.unwrap()),
                "This key does not open this account’s recovery data. Check every character."
            );
        });
        view.update_in(vcx, |v, window, cx| {
            v.key_entry.submit();
            v.sync_turned_on(Ok(Err(SyncError::KeyLength)), window, cx);
            assert_eq!(v.key_entry.field_error, Some("signin.error.keyLength"));
            v.key_entry.submit();
            v.sync_turned_on(Ok(Err(SyncError::Network)), window, cx);
            assert_eq!(
                v.key_entry.banner.as_deref(),
                Some("Couldn’t reach the server. Try again.")
            );
            v.close_dialog(window, cx);
        });
        view.read_with(vcx, |v, cx| {
            assert_eq!(v.dialog, None);
            assert_eq!(v.key.read(cx).value().as_ref(), "", "the field is emptied");
        });
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "dilla-sync-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The prompt shows while this device is known not to sync, and once dismissed it stays dismissed on this device (a
    /// restart reads the same prefs); a device that syncs, or whose sync is not known yet, never shows it.
    #[test]
    fn the_banner_shows_once_and_stays_dismissed() {
        let dir = scratch("banner");
        let prefs = Prefs::instance(&dir);
        let off = state(SyncStatus::Off);
        assert!(banner_shown(&off, Some(&prefs)));
        assert!(!banner_shown(&off, None), "no client, no prompt");
        let unknown = SyncState {
            status: SyncStatus::Off,
            checked: false,
        };
        assert!(!banner_shown(&unknown, Some(&prefs)), "not known yet");
        assert!(!banner_shown(&state(SyncStatus::Syncing), Some(&prefs)));
        dismiss_banner(&prefs);
        assert!(!banner_shown(&off, Some(&prefs)));
        assert!(
            !banner_shown(&off, Some(&Prefs::instance(&dir))),
            "stays dismissed after a restart"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The dismissal is this device's: the core never seeds or records it as a synced setting (its allow-list).
    #[test]
    fn the_dismissal_never_syncs() {
        assert!(!dilla_core::client::synced_setting(BANNER_DISMISSED));
    }

    /// A window drawing the prompt for `sync` and `prefs`, `open` its Turn on sync.
    struct BannerHost {
        sync: SyncState,
        prefs: Prefs,
        open: OpenSync,
    }

    impl gpui::Render for BannerHost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            use gpui::Styled;
            gpui::div().size_full().children(banner_for(
                &self.sync,
                Some(self.prefs.clone()),
                None,
                self.open.clone(),
            ))
        }
    }

    /// T10 review fix 3: the prompt's wiring. Turn on sync runs the shell's opener, which goes to `/settings/devices`
    /// (Devices & sync since the settings redesign); Not now keeps the dismissal in this device's prefs and the prompt is
    /// gone; a device that syncs never shows it.
    #[gpui::test]
    fn the_banner_opens_sync_and_not_now_dismisses_it(cx: &mut gpui::TestAppContext) {
        use std::cell::Cell;
        cx.update(crate::install);
        let dir = scratch("banner-wiring");
        let prefs = Prefs::instance(&dir);
        let opened = Rc::new(Cell::new(0));
        let open: OpenSync = {
            let opened = opened.clone();
            Rc::new(move |_, _| opened.set(opened.get() + 1))
        };
        let (host, vcx) = cx.add_window_view(|_, _| BannerHost {
            sync: state(SyncStatus::Off),
            prefs: prefs.clone(),
            open,
        });
        vcx.run_until_parked();
        // The settings redesign: Sync is part of Devices & sync.
        assert_eq!(open_route().path(), "/settings/devices");
        let turn_on = vcx
            .debug_bounds("banner-sync-line-action")
            .expect("Turn on sync");
        vcx.simulate_click(turn_on.center(), gpui::Modifiers::none());
        assert_eq!(opened.get(), 1, "Turn on sync opens Settings -> Sync");
        let not_now = vcx
            .debug_bounds("banner-sync-line-secondary")
            .expect("Not now");
        vcx.simulate_click(not_now.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(prefs.get::<bool>(BANNER_DISMISSED), Some(true));
        assert!(
            vcx.debug_bounds("banner-sync").is_none(),
            "the prompt is gone"
        );
        // On a device that syncs (and has not dismissed it) the prompt never shows.
        let fresh = scratch("banner-on");
        host.update(vcx, |h, cx| {
            h.prefs = Prefs::instance(&fresh);
            h.sync = state(SyncStatus::Idle { last: UNIX_EPOCH });
            cx.notify();
        });
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("banner-sync").is_none(), "sync is on");
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(fresh);
    }
}
