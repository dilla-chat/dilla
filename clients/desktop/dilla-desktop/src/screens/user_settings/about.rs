//! You → About & updates (the settings redesign, design §2 and §5): the version, updates and start at login.
//!
//! - **Dilla**: "Version" reads "Dilla {version} · {os}" (the version is the build's own, `CARGO_PKG_VERSION`) with a Copy
//!   button that reads "Copied" for [`COPIED_FOR`]; "Updates" says in one sentence what the updater is doing
//!   ([`crate::updater::phase`], read-only) and offers "Check for updates" ([`crate::updater::start_check`], the tray's own
//!   call), with the one action a found or staged update asks for.
//! - **Startup**: "Start Dilla at login", a switch over [`crate::native::autostart`]. Its platform code is the tray's: the
//!   switch calls the same `toggle`, so a debug build changes nothing and a packaged Windows copy follows its startup task.
//!
//! The tray rows stay as they are; the tray and this section read the one "Start Dilla at login" string.

use std::time::Duration;

use gpui::{
    AnyElement, App, ClipboardItem, Context, Entity, IntoElement, ParentElement, SharedString,
    Styled, Subscription, Task, Window, div,
};

use dilla_desktop_ui::components::button::Button;
use dilla_desktop_ui::components::button::ButtonSize;
use dilla_desktop_ui::components::settings::frame::{Section, section_head};
use dilla_desktop_ui::components::settings::group::SettingsGroup;
use dilla_desktop_ui::components::settings::row::SettingsRow;
use dilla_desktop_ui::components::toggle::{Fit, Toggle};

use crate::native::autostart;
use crate::router::UserSection;
use crate::screens::diagnostics::banner;
use crate::slots::{SectionId, SlotCx};
use crate::strings::{t, tf};
use crate::updater::{self, Installed, Phase};

/// How long a Copy button reads "Copied" (README §6: 1.6 s).
pub const COPIED_FOR: Duration = Duration::from_millis(1600);

/// A Copy button's "Copied" state: on for [`COPIED_FOR`] after a press.
pub struct Copied {
    on: bool,
    timer: Option<Task<()>>,
    /// The updater's changes, which redraw the section that shows its phase.
    _updates: Option<Subscription>,
}

impl Copied {
    /// A flag that is off.
    pub fn new() -> Self {
        Self {
            on: false,
            timer: None,
            _updates: None,
        }
    }

    /// Whether the button reads "Copied" now.
    pub fn on(&self) -> bool {
        self.on
    }

    /// Turns it on and back off after [`COPIED_FOR`]; a press while it is on starts the time over.
    pub fn flash(&mut self, cx: &mut Context<Self>) {
        self.on = true;
        self.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            let _ = this.update(cx, |this, cx| {
                this.on = false;
                cx.notify();
            });
        }));
        cx.notify();
    }
}

impl Default for Copied {
    fn default() -> Self {
        Self::new()
    }
}

/// The keyed flag of the Copy button `id` in this window.
pub fn copied_flag(id: &'static str, window: &mut Window, cx: &mut App) -> Entity<Copied> {
    window.use_keyed_state(id, cx, |_, _| Copied::new())
}

/// This device's system as the version line names it ("Linux", "macOS", "Windows"); empty for one the app does not know.
fn os_name() -> &'static str {
    dilla_client::features::devices::desktop_os(dilla_client::features::devices::this_platform())
        .unwrap_or_default()
}

/// "Dilla {version} · {os}": the line the Version row shows and Copy copies.
pub fn version_line() -> String {
    tf(
        "settingsRedesign.about.versionValue",
        &[("version", env!("CARGO_PKG_VERSION")), ("os", os_name())],
    )
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0))
}

/// "Dilla is up to date. Checked {when} at {time}." for a check at `checked_ms`, read at `now_ms`: today, yesterday or the
/// date (as the message day divider writes it), by calendar day in `zone`.
pub fn checked_sentence(
    checked_ms: u64,
    now_ms: u64,
    zone: crate::format::Zone,
    locale: &str,
) -> String {
    let (ts, now) = (checked_ms / 1000, now_ms / 1000);
    let time = crate::format::time_in(ts, zone);
    let day = crate::format::day_divider_in(ts, now, zone, locale);
    if day == t("layout.log.today") {
        tf("settingsRedesign.about.upToDate", &[("time", &time)])
    } else if day == t("layout.log.yesterday") {
        tf(
            "settingsRedesign.about.upToDateYesterday",
            &[("time", &time)],
        )
    } else {
        tf(
            "settingsRedesign.about.upToDateOn",
            &[("date", &day), ("time", &time)],
        )
    }
}

/// The Updates row's sentence for `phase` of a copy installed as `installed`; `checked_ms` is when the last check found
/// nothing newer.
pub fn updates_sentence(installed: &Installed, phase: &Phase, checked_ms: Option<u64>) -> String {
    match installed {
        Installed::Store => return t("desktop.update.store").to_owned(),
        Installed::MovedToStore => return t("desktop.update.moved.title").to_owned(),
        Installed::SelfUpdating { .. } | Installed::PackageManager | Installed::Manual => {}
    }
    match phase {
        Phase::Idle => match checked_ms {
            Some(ms) => checked_sentence(
                ms,
                now_ms(),
                &crate::format::local_zone,
                &crate::format::date_locale(),
            ),
            None => t("settingsRedesign.about.phase.idle").to_owned(),
        },
        Phase::Checking => t("settingsRedesign.about.phase.checking").to_owned(),
        Phase::Downloading => t("settingsRedesign.about.phase.downloading").to_owned(),
        Phase::Available {
            version,
            package_manager,
            ..
        } => tf(
            if *package_manager {
                "settingsRedesign.about.phase.available"
            } else {
                "settingsRedesign.about.phase.availableDownload"
            },
            &[("version", version)],
        ),
        Phase::Ready { version } => tf(
            "settingsRedesign.about.phase.ready",
            &[("version", version)],
        ),
        Phase::Failed { message } => t(message).to_owned(),
    }
}

/// [`updates_sentence`] of this app now. Where a server refuses this version, finding nothing newer does not mean that the
/// app is up to date.
pub fn updates_now(cx: &App) -> String {
    let (installed, phase) = (updater::installed_now(cx), updater::phase(cx));
    let checked = updater::last_checked_ms(cx);
    let nothing_newer = phase == Phase::Idle && checked.is_some();
    if nothing_newer && updater::checks_feed(&installed) && banner::refused(cx) {
        return t("update.requiredUnavailable").to_owned();
    }
    updates_sentence(&installed, &phase, checked)
}

/// The Version row (you-10-about.png): the line is the hint under "Version", Copy the row's control.
fn version_row(window: &mut Window, cx: &mut App) -> AnyElement {
    let flag = copied_flag("about-copied", window, cx);
    let copied = flag.read(cx).on();
    let line_text = version_line();
    let label = if copied {
        t("settingsRedesign.about.copied")
    } else {
        t("settingsRedesign.about.copy")
    };
    let copy = line_text.clone();
    crate::screens::settings_reveal::anchored(
        "about-version",
        SettingsRow::new("about-version", t("settingsRedesign.about.version"))
            .hint(SharedString::from(line_text))
            .child(
                Button::new("about-copy", label)
                    .size(ButtonSize::SettingsRow)
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                        flag.update(cx, |c, cx| c.flash(cx));
                    }),
            ),
    )
}

/// The Updates row: the sentence under the label, the buttons at its end.
fn updates_row(window: &mut Window, cx: &mut App) -> AnyElement {
    // The updater's changes redraw this section (a check ending, an update found).
    let watch = window.use_keyed_state("about-updates", cx, |_, cx| {
        let mut flag = Copied::new();
        flag._updates = Some(updater::observe(cx, |_, cx| cx.notify()));
        flag
    });
    let _ = watch;
    let installed = updater::installed_now(cx);
    let phase = updater::phase(cx);
    let sentence = updates_now(cx);
    let busy = matches!(phase, Phase::Checking | Phase::Downloading);
    let mut buttons = div().flex().items_center().gap_2();
    match installed {
        Installed::MovedToStore => {
            buttons = buttons.child(
                Button::new("about-store", t("desktop.update.moved.row"))
                    .size(ButtonSize::SettingsRow)
                    .on_click(|_, _, cx| updater::open_store_page(cx)),
            );
        }
        Installed::Store => {}
        Installed::SelfUpdating { .. } | Installed::PackageManager | Installed::Manual => {
            match &phase {
                Phase::Ready { .. } => {
                    buttons = buttons.child(
                        Button::new("about-restart", t("desktop.update.restart"))
                            .size(ButtonSize::SettingsRow)
                            .on_click(|_, _, cx| updater::restart_to_update(cx)),
                    );
                }
                Phase::Available {
                    tag,
                    package_manager: false,
                    ..
                } => {
                    let tag = tag.clone();
                    buttons = buttons.child(
                        Button::new("about-release", t("desktop.update.releasePage"))
                            .size(ButtonSize::SettingsRow)
                            .on_click(move |_, _, cx| updater::open_release_page(&tag, cx)),
                    );
                }
                _ => {}
            }
            buttons = buttons.child(
                Button::new("about-check", t("settingsRedesign.about.check"))
                    .size(ButtonSize::SettingsRow)
                    .disabled(busy)
                    .on_click(|_, _, cx| updater::start_check(true, cx)),
            );
        }
    }
    crate::screens::settings_reveal::anchored(
        "about-updates",
        SettingsRow::new("about-updates", t("settingsRedesign.about.updates"))
            .hint(SharedString::from(sentence))
            .child(buttons),
    )
}

/// The Start at login row: a switch over the platform's own implementation.
fn startup_row() -> AnyElement {
    let label = autostart::start_at_login_label();
    let changeable = autostart::changeable();
    let mut row =
        SettingsRow::new("about-startup", label).hint(t("settingsRedesign.about.startAtLoginHint"));
    if !changeable {
        // The package's task is held in Windows Settings: only there is it turned back on.
        row = row.reason(SharedString::new_static(t(
            "desktop.autostart.windowsSettings",
        )));
    }
    crate::screens::settings_reveal::anchored(
        "about-startup",
        row.child(
            Toggle::new("about-startup-switch", label, autostart::enabled())
                .fit(Fit::Row)
                .disabled(!changeable)
                .on_change(|_, _, cx| autostart::toggle(cx)),
        ),
    )
}

/// Draws the About & updates section.
pub fn view(ctx: &SlotCx, window: &mut Window, cx: &mut App) -> AnyElement {
    // The About theme plays while this section draws (seasonal sounds spec A2).
    super::about_theme::keep(ctx, window, cx);
    let dilla = SettingsGroup::new("about-dilla", t("settingsRedesign.about.group.dilla"))
        .card(vec![version_row(window, cx), updates_row(window, cx)]);
    let startup = SettingsGroup::new(
        "about-startup-group",
        t("settingsRedesign.about.group.startup"),
    )
    .card(vec![startup_row()]);
    Section::new(section_head(
        t("settingsRedesign.nav.group.support"),
        crate::screens::settings_map::label(SectionId::User(UserSection::About), false),
        t("settingsRedesign.about.intro"),
    ))
    .block(
        div()
            .flex()
            .flex_col()
            .gap(dilla_desktop_ui::tokens::settings::GROUP_GAP)
            .child(dilla)
            .child(startup),
    )
    .into_div()
    .into_any_element()
}
