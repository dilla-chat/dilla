//! How each section of the server settings draws (the `*_section` methods of [`Body`]) and the dialogs it opens.

use dilla_client::features::server_admin::{AFK_TIMEOUTS, Direction, SLOW_STEPS, is_private, nfc};
use dilla_client::state::Channel;
use dilla_client::state::server_admin::GifRating;
use gpui::Focusable as _;
use gpui::{
    AnyElement, App, ClickEvent, Context, InteractiveElement as _, IntoElement, ParentElement,
    SharedString, Styled, Window, div, prelude::FluentBuilder as _, px,
};

use dilla_desktop_ui::IconName;
use dilla_desktop_ui::a11y::{Accessible, Live, Role};
use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::components::confirm_dialog::{ConfirmDialog, Tone};
use dilla_desktop_ui::components::dialog::{Dialog, DialogKind};
use dilla_desktop_ui::components::icon_button::{IconButton, IconButtonSize};
use dilla_desktop_ui::components::segmented::Segmented;
use dilla_desktop_ui::components::select::Select;
use dilla_desktop_ui::components::server_settings::layout;
use dilla_desktop_ui::components::server_settings::permission_grid::{
    GridGroup, GridRow, PermissionGrid,
};
use dilla_desktop_ui::components::settings::frame::{Section, section_head, section_header};
use dilla_desktop_ui::components::settings::group::SettingsGroup;
use dilla_desktop_ui::components::settings::row::{GroupPosition, Layout, Leading, SettingsRow};
use dilla_desktop_ui::components::settings::states::{CouldNotLoad, EmptyCard, Skeleton};
use dilla_desktop_ui::components::text_field::TextField;
use dilla_desktop_ui::components::toggle::{Fit, Toggle};
use dilla_desktop_ui::components::trailing_slot::TrailingSlot;
use dilla_desktop_ui::metrics::Density;
use dilla_desktop_ui::text::{line, line_height};
use dilla_desktop_ui::tokens::{color, font, radius, settings, text};

use super::{Body, Dialogue};
use crate::router::ServerSection;
use crate::screens::picture_flow::{self, PictureOwner};
use crate::screens::server_settings::model;
use crate::strings::{t, tf};

/// The automation id of an element the screen makes one of per row: interned, so a name keeps one `&'static str`.
pub(in crate::screens::server_settings) fn track_id(id: String) -> &'static str {
    use std::cell::RefCell;
    use std::collections::HashMap;
    thread_local! {
        // App-wide by design (final review sweep): interned automation ids (element names, never a client handle).
        static IDS: RefCell<HashMap<String, &'static str>> = RefCell::new(HashMap::new());
    }
    IDS.with(|ids| {
        let mut ids = ids.borrow_mut();
        if let Some(known) = ids.get(&id) {
            return *known;
        }
        let leaked: &'static str = Box::leak(id.clone().into_boxed_str());
        ids.insert(id, leaked);
        leaked
    })
}

/// The GIF key's row as the column measures it: its label and its buttons' labels.
type GifKeyRow<'a> = Option<(&'a str, &'a [&'a str])>;

/// A handler of the settings' own entity, for the components that take a plain closure.
pub(in crate::screens::server_settings) fn act(
    cx: &Context<Body>,
    f: impl Fn(&mut Body, &mut Window, &mut Context<Body>) + 'static,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let view = cx.entity().downgrade();
    move |window, app| {
        let _ = view.update(app, |this, cx| f(this, window, cx));
    }
}

/// [`act`] for a click.
pub(in crate::screens::server_settings) fn act_click(
    cx: &Context<Body>,
    f: impl Fn(&mut Body, &mut Window, &mut Context<Body>) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let view = cx.entity().downgrade();
    move |_, window, app| {
        let _ = view.update(app, |this, cx| f(this, window, cx));
    }
}

/// The user agent's `h3` size (`font-size: 1.17em`), which `.dw-settings-section h3` keeps.
const UA_H3_EM: f32 = 1.17;
/// The user agent's `h4` block margins (`margin-block: 1.33em`), which `.dw-admin-name` keeps.
const UA_H4_MARGIN_EM: f32 = 1.33;

fn dim(text_: impl Into<SharedString>) -> AnyElement {
    div()
        .child(line(
            text_,
            text::UI,
            dilla_desktop_ui::text::root_line_height(text::UI),
            color::FG_2,
        ))
        .into_any_element()
}

pub(in crate::screens::server_settings) fn alert(text_: impl Into<SharedString>) -> AnyElement {
    div()
        .child(line(
            text_,
            text::SM,
            dilla_desktop_ui::text::root_line_height(text::SM),
            color::DANGER,
        ))
        .into_any_element()
}

/// A small accent chip after a channel's name (`.dw-admin-tag`).
fn tag(label: &str) -> AnyElement {
    div()
        .flex_none()
        .px(layout::TAG_PAD_X)
        .rounded(radius::TAG)
        .bg(color::ACCENT_CHIP)
        .child(
            line(
                label.to_uppercase(),
                text::CHIP,
                line_height(text::CHIP, 1.4),
                color::ACCENT_2,
            )
            .weight(font::WEIGHT_LABEL),
        )
        .into_any_element()
}

fn slow_label(seconds: u32) -> &'static str {
    t(match seconds {
        0 => "slow.off",
        5 => "slow.s5",
        10 => "slow.s10",
        30 => "slow.s30",
        60 => "slow.m1",
        300 => "slow.m5",
        900 => "slow.m15",
        3600 => "slow.h1",
        _ => "slow.h6",
    })
}

/// The inactive timeout's option label, with its unit ("1 min" to "1 hour").
fn timeout_label(seconds: u64) -> &'static str {
    t(match seconds {
        60 => "settingsRedesign.overview.timeout.1m",
        300 => "settingsRedesign.overview.timeout.5m",
        900 => "settingsRedesign.overview.timeout.15m",
        1800 => "settingsRedesign.overview.timeout.30m",
        _ => "settingsRedesign.overview.timeout.1h",
    })
}

fn shown_name(m: &dilla_client::state::Member) -> String {
    if m.display.is_empty() {
        m.username.clone()
    } else {
        m.display.clone()
    }
}

impl Body {
    // ---- Overview ----

    pub(super) fn overview_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let access = self.access();
        let name = self.server_name();
        let draft = self.overview.borrow().clone();
        let mut out: Vec<AnyElement> = Vec::new();
        let mut groups = div().flex().flex_col().gap(settings::GROUP_GAP);
        if access.loaded && access.manage_community {
            // Identity: the icon (saved at once through the crop dialog, never part of the draft) and the name (the draft).
            let wid = window.window_handle().window_id();
            let owner = PictureOwner::Server(self.community);
            out.extend(picture_flow::dialog(wid, owner, cx));
            let icon_row = self.server_icon_row(wid, &name, cx);
            let mut field = TextField::new("server-name", t("admin.overview.name"), &self.name)
                .disabled(draft.busy);
            let refused = !draft.afk_failure && draft.error.is_some();
            if refused && let Some(e) = &draft.error {
                field = field.error(e.clone());
            }
            // The label is the accessible name only (`.dw-overview-field`): out of sight, unless a refusal needs room.
            let framed = if refused {
                div().w(layout::text_input_width()).child(field)
            } else {
                div()
                    .w(layout::text_input_width())
                    .h(layout::FIELD_H)
                    .overflow_hidden()
                    .child(div().mt(layout::hidden_label_offset()).child(field))
            };
            let name_row = SettingsRow::new("server-name-row", t("admin.overview.name"))
                .hint(t("admin.overview.hint"))
                .child(framed);
            groups = groups.child(
                SettingsGroup::new(
                    "overview-identity",
                    t("settingsRedesign.overview.group.identity"),
                )
                .card(vec![icon_row, name_row.into_any_element()]),
            );
        }
        // Voice: the inactive timeout, part of the Overview draft (ruling R4), with units ("1 min" to "1 hour").
        let options: Vec<(String, &'static str)> = AFK_TIMEOUTS
            .iter()
            .map(|n| (n.to_string(), timeout_label(*n)))
            .collect();
        let pairs: Vec<(&str, &str)> = options.iter().map(|(v, l)| (v.as_str(), *l)).collect();
        let on_pick = {
            let view = cx.entity().downgrade();
            move |value: &str, _: &mut Window, app: &mut App| {
                if let Ok(seconds) = value.parse::<u64>() {
                    let _ = view.update(app, |this, cx| {
                        let mut d = this.overview.borrow_mut();
                        d.timeout = seconds;
                        d.afk_failure = false;
                        d.error = None;
                        drop(d);
                        cx.notify();
                    });
                }
            }
        };
        let afk_failed = self
            .state
            .server_admin
            .afk_load_failed
            .get(&self.community)
            .copied()
            .unwrap_or(false);
        let mut afk = SettingsRow::new("afk-row", t("admin.overview.afk"))
            .hint(t("admin.overview.afkHint"))
            .child(
                Segmented::new("afk-timeout", &pairs, draft.timeout.to_string())
                    .settings()
                    .label(t("admin.overview.afk"))
                    .disabled(draft.timeout_base.is_none() || draft.busy)
                    .on_change(on_pick),
            );
        if afk_failed {
            afk = afk.reason(t("admin.afk.loadError").into());
        }
        // The timeout's own refusal shows under its row (the draft bar says the save failed).
        let afk_error = draft
            .afk_failure
            .then(|| draft.error.clone())
            .flatten()
            .map(|e| {
                div()
                    .px(settings::ROW_PAD_X)
                    .pb(settings::ROW_PAD_Y)
                    .child(alert(e))
            });
        groups = groups.child(
            SettingsGroup::new("overview-voice", t("settingsRedesign.overview.group.voice")).card(
                vec![
                    div()
                        .flex()
                        .flex_col()
                        .child(afk)
                        .children(afk_error)
                        .into_any_element(),
                ],
            ),
        );
        let section = Section::new(section_head(
            t("settingsRedesign.nav.group.server"),
            t("admin.overview.title"),
            t("settingsRedesign.overview.intro"),
        ))
        .block(groups);
        out.insert(0, section.into_div().into_any_element());
        out
    }

    /// Overview's "Server icon" row: the icon (a drop target) before the label, the hint, Change and Remove; it saves at
    /// once through the crop dialog, outside the draft. A refusal shows under the row.
    fn server_icon_row(
        &self,
        wid: gpui::WindowId,
        name: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use dilla_desktop_ui::components::avatar::{Animate, Avatar, AvatarSize};
        let owner = PictureOwner::Server(self.community);
        let step = self.state.avatars.icon_saving.get(&self.community).copied();
        let busy = picture_flow::busy(wid, owner, cx) || step.is_some();
        let set = self.state.avatars.icons.contains_key(&self.community);
        let avatar = Avatar::new(
            (gpui::ElementId::from("server-icon-drop"), "avatar"),
            name.to_owned(),
        )
        .size(AvatarSize::Confirm)
        .shape(owner.shape())
        .picture(crate::screens::avatars::server_icon(
            wid,
            self.community,
            cx,
        ))
        .animate(Animate::Always);
        let target = div()
            .id((gpui::ElementId::from("server-icon-drop"), "target"))
            .flex_none()
            .rounded(radius::XXL)
            .drag_over::<gpui::ExternalPaths>(|s, _, _, _| s.bg(color::HOVER))
            .on_drop(move |paths: &gpui::ExternalPaths, window, cx| {
                picture_flow::dropped(owner, paths, window, cx);
            })
            .child(avatar);
        let mut row = SettingsRow::new("server-icon", t("avatar.icon.label"))
            .hint(t("settingsRedesign.overview.iconHint"))
            .leading(Leading::ServerIcon(
                crate::tracked_box("server-icon-drop", target).into_any_element(),
            ));
        let progress = step
            .map(picture_flow::step_key)
            .or_else(|| busy.then_some("avatar.saving.processing"))
            .map(t);
        if let Some(text_) = progress {
            row = row.child(
                div()
                    .id("picture-progress")
                    .debug_selector(|| "picture-progress".to_owned())
                    .a11y(Role::Label, text_)
                    .live(Live::Polite)
                    .child(line(
                        text_,
                        text::XS,
                        dilla_desktop_ui::text::root_line_height(text::XS),
                        color::FG_3,
                    )),
            );
        }
        row = row.child(crate::tracked_box(
            "server-icon-change",
            Button::new("server-icon-change", t("avatar.change"))
                .size(ButtonSize::SettingsRow)
                .disabled(busy)
                .on_click(move |_, window, cx| picture_flow::pick(owner, window, cx)),
        ));
        if set {
            row = row.child(crate::tracked_box(
                "server-icon-remove",
                Button::new("server-icon-remove", t("avatar.remove"))
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::SettingsRow)
                    .disabled(busy)
                    .on_click(move |_, window, cx| picture_flow::remove(owner, window, cx)),
            ));
        }
        let mut cell = div()
            .id("server-icon-cell")
            .flex()
            .flex_col()
            .min_w_0()
            .child(row);
        if let Some(key) = picture_flow::error_of(wid, owner, cx) {
            cell = cell.child(
                div()
                    .id("server-icon-error")
                    .a11y(Role::Alert, t(key))
                    .live(Live::Assertive)
                    .px(settings::ROW_PAD_X)
                    .pb(settings::ROW_PAD_Y)
                    .child(dilla_desktop_ui::text::flow_paragraph(
                        t(key),
                        text::BTN,
                        dilla_desktop_ui::text::root_line_height(text::BTN),
                        color::DANGER,
                    )),
            );
        }
        cell.into_any_element()
    }

    fn close_dialogue(&self, cx: &Context<Self>) -> impl Fn(&mut Window, &mut App) + 'static {
        act(cx, |this, _, cx| {
            if !this.dialogue_busy {
                this.dialogue = Dialogue::None;
                this.dialogue_error = None;
                cx.notify();
            }
        })
    }

    fn leave_dialog(&mut self, name: &str, cx: &mut Context<Self>) -> AnyElement {
        ConfirmDialog::new(
            "leave-dialog",
            tf("admin.leave.title", &[("server", name)]),
            tf("admin.leave.body", &[("server", name)]),
            t("admin.leave.confirm"),
            t("admin.leave.busy"),
            t("admin.cancel"),
        )
        .tone(Tone::Danger)
        .open(self.dialogue == Dialogue::Leave)
        .busy(self.dialogue_busy)
        .error(self.dialogue_error.clone())
        .on_confirm(act(cx, |this, window, cx| this.leave(window, cx)))
        .on_close(self.close_dialogue(cx))
        .into_any_element()
    }

    // ---- Channels ----

    pub(super) fn channels_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let density = Density::of(window, cx);
        // The releases name field follows the channel's name until it is edited (the read, or a rename elsewhere, moves it).
        let base = model::releases_name_base(&self.state, self.community);
        if base != self.releases_name_base {
            let untouched = self.releases_name.read(cx).value().as_ref() == self.releases_name_base;
            self.releases_name_base = base.clone();
            if untouched {
                self.releases_name
                    .update(cx, |s, cx| s.set_value(base, window, cx));
            }
        }
        let afk = self.afk_channel();
        let all = self.channels();
        let groups = model::grouped(&all);
        let categories: Vec<&Channel> = groups.iter().filter_map(|g| g.category).collect();
        let access = self.access();
        // Re-review N4: the one overwrites slice; `None` while unread (then no channel is called private).
        let overwrites =
            dilla_client::state::server_admin::overwrites_in(&self.state, self.community);
        let mut out: Vec<AnyElement> =
            vec![section_header(t("admin.channels.title"), None).into_any_element()];
        out.push(
            div()
                .flex()
                .pb(layout::SECTION_GAP)
                .child(crate::tracked_box(
                    "new-category",
                    Button::new("new-category-button", t("admin.channels.newCategory")).on_click(
                        act_click(cx, |this, _, cx| {
                            this.dialogue = Dialogue::Category;
                            this.dialogue_error = None;
                            cx.notify();
                        }),
                    ),
                ))
                .into_any_element(),
        );
        out.push(self.releases_row(cx));
        if let Some(e) = &self.move_error {
            out.push(alert(e.clone()));
        }
        for group in &groups {
            let mut block = div().flex().flex_col().pb(layout::GROUP_GAP);
            let head_name: String = group.category.map_or_else(
                || t("admin.channels.noCategory").to_owned(),
                |c| c.name.clone(),
            );
            let mut head = div()
                .flex()
                .items_center()
                .gap(layout::INVITE_GAP)
                .h(layout::HEAD_H)
                .pr(layout::LIST_PAD_X)
                // `.dw-admin-group`: its head and its card `--row-gap` apart.
                .mb(density.row_gap())
                .child(
                    div().flex_1().min_w_0().child(
                        // The `h3` inherits the page's `--text-base` (`.dw-admin-grouphead h3 { font-size: inherit }`).
                        line(
                            head_name,
                            text::BASE,
                            dilla_desktop_ui::text::root_line_height(text::BASE),
                            color::FG,
                        )
                        .weight(font::WEIGHT_DISPLAY)
                        .ellipsis(),
                    ),
                );
            if let Some(category) = group.category {
                let (up, down) = model::category_slots(&categories, category);
                head = head.child(self.row_controls(category, up, down, false, cx));
            }
            block = block.child(head);
            // The list is one bordered card; its rows are divided by hairlines, 1px apart.
            let mut card = div()
                .flex()
                .flex_col()
                .gap(layout::LIST_GAP)
                .border_1()
                .border_color(color::HAIRLINE)
                .rounded(radius::XL)
                .overflow_hidden();
            for (i, c) in group.channels.iter().enumerate() {
                let (up, down) = model::move_slots(group, afk, c);
                let fixed = model::fixed(c, afk);
                let private = access.everyone.is_some_and(|e| {
                    overwrites
                        .as_ref()
                        .is_some_and(|rows| is_private(rows, c.id, e))
                });
                let mut row = div()
                    .flex()
                    .items_center()
                    .gap(layout::INVITE_GAP)
                    .h(layout::LIST_ROW_H)
                    .px(layout::LIST_PAD_X)
                    .border_color(color::HAIRLINE)
                    .when(i > 0, |r| r.border_t_1())
                    .child(
                        // `.dw-admin-name` takes the page's `--text-base`.
                        div().flex_1().min_w_0().child(
                            line(
                                model::shown(c),
                                text::BASE,
                                dilla_desktop_ui::text::root_line_height(text::BASE),
                                color::FG,
                            )
                            .ellipsis(),
                        ),
                    );
                if private {
                    row = row.child(tag(t("chperm.privateTag")));
                }
                row = row.child(self.row_controls(c, up, down, fixed, cx));
                card = card.child(row);
            }
            // An empty category keeps its list (the web renders the empty `ul`): its two edges draw one line under the
            // heading.
            block = block.child(card);
            out.push(block.into_any_element());
        }
        out.push(self.edit_dialog(window, cx));
        out.push(self.delete_dialog(cx));
        out.push(self.category_dialog(window, cx));
        out.push(self.private_dialog(cx));
        out.push(self.releases_dialog(cx));
        out
    }

    /// The "Releases channel" setting: the switch with its name field, held with its reason when the instance cannot post
    /// releases here. Its state is the switch's own (on or off, held or not), which a screen reader announces as it changes.
    fn releases_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let settings = self.state.server_admin.releases.get(&self.community);
        let on = settings.is_some_and(|s| s.enabled);
        let reason = model::releases_reason(settings);
        let held = settings.is_none() || reason.is_some() || self.releases_busy;
        let hint = t(reason.unwrap_or("admin.releases.hint")).to_owned();
        // The name is the field's accessible name only, as the Overview's is: out of sight, unless a refusal needs room.
        let field = TextField::new(
            "releases-name",
            t("admin.releases.name"),
            &self.releases_name,
        )
        .disabled(held);
        let framed = div()
            .w(layout::text_input_width())
            .h(layout::FIELD_H)
            .overflow_hidden()
            .child(div().mt(layout::hidden_label_offset()).child(field));
        let switch = crate::tracked_box(
            "releases-switch",
            Toggle::new("releases-toggle", t("admin.releases.label"), on)
                .fit(Fit::Row)
                .backdrop(color::SURFACE)
                .disabled(held)
                .description(hint.clone())
                .on_change(act_bool_in(cx, |this, on, window, cx| {
                    this.switch_releases(on, window, cx)
                })),
        );
        // `role="alert"`: a refusal is read out as it arrives, and stays beside the row's own hint.
        let refusal = self.releases_error.clone().map(|e| {
            div()
                .id("releases-error")
                .a11y(Role::Alert, e.clone())
                .live(Live::Assertive)
                .pt(layout::INVITE_GAP)
                .child(line(
                    e,
                    text::SM,
                    dilla_desktop_ui::text::root_line_height(text::SM),
                    color::DANGER,
                ))
        });
        div()
            .flex()
            .flex_col()
            .pb(layout::SECTION_GAP)
            .child(
                div().flex().child(
                    div().flex_1().min_w_0().child(
                        SettingsRow::new("releases-row", t("admin.releases.label"))
                            .hint(hint)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(layout::INVITE_GAP)
                                    .child(framed)
                                    .child(switch),
                            )
                            .position(GroupPosition::Only),
                    ),
                ),
            )
            .children(refusal)
            .into_any_element()
    }

    /// The confirm before the releases channel stops: the channel stays, as a read-only channel.
    fn releases_dialog(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let name = model::releases_name_base(&self.state, self.community);
        ConfirmDialog::new(
            "releases-off-dialog",
            t("admin.releases.off.title"),
            tf("admin.releases.off.body", &[("name", &name)]),
            t("admin.releases.off.confirm"),
            t("admin.releases.off.confirm"),
            t("admin.cancel"),
        )
        .tone(Tone::Accent)
        .open(self.dialogue == Dialogue::ReleasesOff)
        .busy(self.releases_busy)
        .error(self.dialogue_error.clone())
        .on_confirm(act(cx, |this, window, cx| {
            this.set_releases(false, window, cx)
        }))
        .on_close(act(cx, |this, _, cx| {
            if !this.releases_busy {
                this.dialogue = Dialogue::None;
                this.dialogue_error = None;
                cx.notify();
            }
        }))
        .into_any_element()
    }

    /// The four fixed trailing slots of a row: up, down, edit, delete (the ManageList grammar). The AFK row keeps its
    /// slots but draws no moves and no delete.
    fn row_controls(
        &self,
        c: &Channel,
        up: bool,
        down: bool,
        fixed: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = c.id;
        let hex = c.id.hex();
        let afk = self.afk_channel() == Some(c.id);
        let button = |key: &'static str, icon: IconName, label: String, enabled: bool| {
            // The web's IconButton default: 32px with an 18px glyph, filling the 32px slot.
            IconButton::new(SharedString::from(format!("{key}-{hex}")), icon, label)
                .size(IconButtonSize::S32)
                .disabled(!enabled)
        };
        let up_slot = (!fixed).then(|| {
            button(
                "move-up",
                IconName::ArrowUp,
                tf("admin.channels.upLabel", &[("name", &c.name)]),
                up,
            )
            .on_click(act_click(cx, move |this, window, cx| {
                this.move_channel(id, Direction::Up, window, cx)
            }))
        });
        let down_slot = (!fixed).then(|| {
            button(
                "move-down",
                IconName::ArrowDown,
                tf("admin.channels.downLabel", &[("name", &c.name)]),
                down,
            )
            .on_click(act_click(cx, move |this, window, cx| {
                this.move_channel(id, Direction::Down, window, cx)
            }))
        });
        let edit = button(
            "edit",
            IconName::SquarePen,
            tf("admin.channels.editLabel", &[("name", &c.name)]),
            true,
        )
        .on_click(act_click(cx, move |this, window, cx| {
            this.open_edit(id, window, cx)
        }));
        let delete = (!afk).then(|| {
            button(
                "delete",
                IconName::X,
                tf("admin.channels.deleteLabel", &[("name", &c.name)]),
                true,
            )
            .on_click(act_click(cx, move |this, _, cx| {
                this.dialogue = Dialogue::Delete(id);
                this.dialogue_error = None;
                cx.notify();
            }))
        });
        let slot = |key: &'static str, child: Option<AnyElement>| {
            let slot = TrailingSlot::new(SharedString::from(format!("slot-{key}-{hex}")));
            match child {
                Some(b) => slot.child(b),
                None => slot,
            }
        };
        // The automation drives the button by the channel's name; a shipping build keys it by the channel's id, so the
        // interned ids are bounded by the channels and a rename never adds one (re-review minor).
        #[cfg(feature = "automation")]
        let edit_id = track_id(format!("edit-{}", c.name));
        #[cfg(not(feature = "automation"))]
        let edit_id = track_id(format!("edit-{}", c.id.hex()));
        let edit = crate::tracked_box(edit_id, edit);
        div()
            .flex()
            .flex_none()
            .gap(layout::TRAIL_GAP)
            .items_center()
            .child(slot("up", up_slot.map(IntoElement::into_any_element)))
            .child(slot("down", down_slot.map(IntoElement::into_any_element)))
            .child(slot("edit", Some(edit.into_any_element())))
            .child(slot("delete", delete.map(IntoElement::into_any_element)))
            .into_any_element()
    }

    /// The two dialogs reachable from a channel's Edit: the edit form and the private-channel question. The shell draws them
    /// over the conversation for the channel row menu's Edit channel.
    pub fn edit_dialogs(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![self.edit_dialog(window, cx), self.private_dialog(cx)]
    }

    fn edit_dialog(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Dialogue::Edit(channel_id) = self.dialogue else {
            return div().into_any_element();
        };
        let Some(c) = self.state.channel(channel_id).cloned() else {
            return div().into_any_element();
        };
        let access = self.access();
        let afk = self.afk_channel() == Some(c.id);
        let title = match c.kind {
            2 => tf("admin.channel.titleCategory", &[("name", &c.name)]),
            1 => tf("admin.channel.titleVoice", &[("name", &c.name)]),
            _ => tf("admin.channel.titleText", &[("name", &c.name)]),
        };
        // The fields' hints wrap at the dialog body's width, as the web's do.
        let measure = DialogKind::Form.body_width(f32::from(window.viewport_size().width));
        let mut body = div().flex().flex_col().gap(layout::SECTION_GAP);
        body = body.child(
            TextField::new("edit-name", t("admin.channel.name"), &self.edit_name)
                .hint(t(if c.kind == 0 {
                    "admin.channel.nameHintSlug"
                } else {
                    "admin.channel.nameHint"
                }))
                .hint_width(measure)
                .disabled(self.dialogue_busy),
        );
        if c.kind == 0 {
            body = body.child(
                TextField::new("edit-topic", t("admin.channel.topic"), &self.edit_topic)
                    .hint(t("admin.channel.topicHint"))
                    .hint_width(measure)
                    .disabled(self.dialogue_busy),
            );
        }
        let categories: Vec<&Channel> = self
            .channels()
            .into_iter()
            .filter(|x| x.kind == 2)
            .collect();
        // With no category in the server there is nothing to choose: no Category field (Jonas 2026-12-07).
        if c.kind != 2 && !categories.is_empty() {
            let mut options: Vec<(String, String)> =
                vec![("top".into(), t("admin.channels.noCategory").to_owned())];
            options.extend(categories.iter().map(|x| (x.id.hex(), x.name.clone())));
            let pairs: Vec<(&str, &str)> = options
                .iter()
                .map(|(v, l)| (v.as_str(), l.as_str()))
                .collect();
            body = body.child(
                Select::new(
                    "edit-category",
                    t("admin.channel.category"),
                    &pairs,
                    self.edit_parent.clone(),
                )
                .disabled(self.dialogue_busy)
                .on_change(act_value(cx, |this, value, _w, cx| {
                    this.edit_parent = value.to_owned();
                    cx.notify();
                })),
            );
        }
        if c.kind == 0 {
            let options: Vec<(String, &str)> = SLOW_STEPS
                .iter()
                .map(|s| (s.to_string(), slow_label(*s)))
                .collect();
            let pairs: Vec<(&str, &str)> = options.iter().map(|(v, l)| (v.as_str(), *l)).collect();
            body = body.child(
                Select::new(
                    "edit-slowmode",
                    t("slow.label"),
                    &pairs,
                    self.edit_slow.clone(),
                )
                .hint(t("slow.hint"))
                .hint_width(measure)
                .disabled(self.dialogue_busy)
                .on_change(act_value(cx, |this, value, _w, cx| {
                    this.edit_slow = value.to_owned();
                    cx.notify();
                })),
            );
        }
        // Part C wave 4: "History for new members", once the channel's own depth is read; saved with the form.
        if model::can_set_history(&c, &access)
            && let Some(value) = self.history_value(&c)
        {
            let options = model::history_options();
            let pairs: Vec<(&str, &str)> = options.iter().map(|(v, l)| (v.as_str(), *l)).collect();
            body = body.child(
                Select::new("edit-history", t("history.setting"), &pairs, value)
                    .hint(t("history.setting.hint"))
                    .hint_width(measure)
                    .disabled(self.dialogue_busy)
                    .on_change(act_value(cx, |this, value, _w, cx| {
                        this.edit_history = value.to_owned();
                        cx.notify();
                    })),
            );
        }
        // Bot v2 Task 22 (integration 3, step 5): the "Bot channel" switch, beside the form.
        if model::can_mark_bot_channel(&c, afk, &access) {
            let id = c.id;
            // One row layout for both switches: the label and its hint at the left, the switch at the right.
            body = body.child(
                SettingsRow::new("bot-channel-row", t("bot.channel.toggle"))
                    .hint(
                        self.bot_mark_error
                            .clone()
                            .unwrap_or_else(|| t("bot.channel.toggleHint").to_owned()),
                    )
                    .child(
                        Toggle::new(
                            "bot-channel",
                            t("bot.channel.toggle"),
                            model::is_bot_channel(&self.state, &c),
                        )
                        .fit(Fit::Row)
                        .backdrop(color::SURFACE)
                        .disabled(self.bot_marking)
                        .on_change(act_bool(cx, move |this, on, cx| {
                            this.mark_bot_channel(id, on, cx)
                        })),
                    )
                    .position(GroupPosition::Only),
            );
        }
        if afk {
            body = body.child(dim(t("afk.channel.note")));
        }
        if c.kind != 2 && access.manage_roles {
            body =
                body.child(self.permissions_panel(&c, afk, measure, Density::of(window, cx), cx));
        }
        if let Some(e) = &self.dialogue_error {
            body = body.child(alert(e.clone()));
        }
        // Task 8: a draft whose Save would hide the channel from this account says so above Save, which is held.
        let hides = self.access_hides(channel_id);
        if hides {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .children(dilla_desktop_ui::text::paragraph(
                        &tf("chperm.access.wouldHide", &[("name", &c.name)]),
                        text::SM,
                        dilla_desktop_ui::text::root_line_height(text::SM),
                        color::DANGER,
                        measure,
                    )),
            );
        }
        let footer_cancel = Button::new("edit-cancel", t("admin.cancel"))
            .size(ButtonSize::Dialog)
            .on_click(act_click(cx, |this, _, cx| {
                if !this.dialogue_busy {
                    this.dialogue = Dialogue::None;
                    this.dialogue_error = None;
                    cx.notify();
                }
            }));
        let save = Button::new(
            "edit-save",
            if self.dialogue_busy {
                t("admin.channel.saving")
            } else {
                t("admin.channel.save")
            },
        )
        .variant(ButtonVariant::Accent)
        .size(ButtonSize::Dialog)
        .disabled(self.dialogue_busy || hides)
        .on_click(act_click(cx, move |this, window, cx| {
            this.save_edit(channel_id, window, cx)
        }));
        // Taller than the dialog's max height, the body scrolls and the footer (Cancel, Save) stays in the window: `Dialog`.
        Dialog::new("edit-channel", title, t("admin.cancel"))
            .kind(DialogKind::Form)
            .show_default_close(false)
            .body(body)
            .footer(footer_cancel)
            // Tracked, so a test can see that the footer stays inside the window.
            .footer(crate::tracked_box("edit-channel-save", save))
            .on_close(self.close_dialogue(cx))
            .into_any_element()
    }

    /// The access picker (Task 8, docs/superpowers/specs/2026-12-06-channel-access-picker-design.md): who can access the
    /// channel as chips (the draft's, when there is one), the private hint under them for a private channel, then the
    /// collapsed Advanced permissions. The AFK channel shows its fixed Everyone and nothing else.
    fn access_picker(
        &self,
        c: &Channel,
        inputs: &super::AccessInputs,
        cx: &Context<Self>,
    ) -> (AnyElement, bool) {
        use crate::screens::access_chips::{fixed_chip, model_chip, option};
        use dilla_client::features::channel_access::ChipTarget;
        use dilla_client::features::server_admin::add_options;
        use dilla_desktop_ui::components::access_picker::AccessPicker;

        let id = c.id;
        let view = self.access_drafted(id, inputs);
        let ctx = inputs.ctx();
        let access: Vec<_> = view
            .access
            .iter()
            .map(|chip| model_chip(chip, &inputs.members, false))
            .collect();
        // Keyed by the channel: an Except row opened in one channel's view stays shut in the next.
        let mut picker = AccessPicker::new(
            SharedString::from(format!(
                "channel-access-{}",
                dilla_client::features::server_admin::hex_id(&id.0)
            )),
            tf("chperm.access.title", &[("name", &c.name)]).into(),
            fixed_chip(view.fixed),
        )
        .access(access);
        if !view.can_add {
            return (picker.into_any_element(), false);
        }
        // A public or a private channel can have exceptions (spec: "crew, except muted"): the picker shows their row when
        // there are any, and "Add exception" to open it when there are none. The AFK channel (nothing to add) returned
        // above.
        let except: Vec<_> = view
            .except
            .iter()
            .map(|chip| model_chip(chip, &inputs.members, true))
            .collect();
        picker = picker.except(Some(except));
        // One search over roles and people this account may name, never a chip already there; Everyone (to make the
        // channel public again) after the roles, only while it is private.
        let shown: Vec<ChipTarget> = view
            .access
            .iter()
            .chain(&view.except)
            .map(|chip| chip.target)
            .collect();
        let mut options = Vec::new();
        let mut people = Vec::new();
        for o in add_options(&[], &ctx) {
            let target = match (o.kind, o.is_everyone) {
                (_, true) => continue,
                (0, _) => ChipTarget::Role(o.target),
                _ => ChipTarget::Member(dilla_client::state::UserId(o.target)),
            };
            if shown.contains(&target) {
                continue;
            }
            if o.kind == 0 {
                options.push(option(target, &o.label));
            } else {
                people.push(option(target, &o.label));
            }
        }
        if view.private {
            options.push(option(ChipTarget::Everyone, ""));
        }
        options.extend(people);
        let picker = picker
            .options(
                options,
                t("chperm.access.add").into(),
                t("chperm.access.except").into(),
            )
            .limit_label(t("chperm.access.searchLimit").into())
            .except_add(
                t("chperm.access.addExcept").into(),
                t("chperm.access.addException").into(),
            )
            .on_remove({
                let view = cx.entity().downgrade();
                move |key: &SharedString, window: &mut Window, app: &mut App| {
                    let _ = view.update(app, |this, cx| this.access_remove(id, key, window, cx));
                }
            })
            .on_add({
                let view = cx.entity().downgrade();
                move |key: &SharedString, except: bool, window: &mut Window, app: &mut App| {
                    let _ =
                        view.update(app, |this, cx| this.access_add(id, key, except, window, cx));
                }
            });
        (picker.into_any_element(), view.private)
    }

    /// ChannelPermissions.tsx, with Task 8's access picker on top: the chips, then the collapsed Advanced permissions over
    /// what had been the panel (Custom permissions: each entry a disclosure over a tri-state grid of the channel's rights
    /// but View channel, rank-gated, and the Add select). While the overwrites are unknown nothing is called public.
    fn permissions_panel(
        &self,
        c: &Channel,
        afk: bool,
        measure: f32,
        density: Density,
        cx: &Context<Self>,
    ) -> AnyElement {
        use dilla_client::features::server_admin::{
            PERM_GROUPS, Tri, add_options, channel_grid_bits, my_channel_bits, perm_entries, tri_of,
        };
        let id = c.id;
        // The section's `<h3>` keeps the user agent's heading (only its margin is reset, `.dw-settings-section h3`): 1.17em of
        // the section's 12px, bold, in the text colour the section inherits (`--fg-2`, layout.json's rgb(140, 147, 158)),
        // not the `--fg` of the `.dw-admin-name` headings.
        let heading = || {
            let size = px(f32::from(text::UI) * UA_H3_EM);
            line(
                t("chperm.title"),
                size,
                dilla_desktop_ui::text::root_line_height(size),
                color::FG_2,
            )
            .weight(font::WEIGHT_DISPLAY)
        };
        let Some(inputs) = self.access_inputs() else {
            // The unread state is the same `.dw-settings-section` (ChannelPermissions.tsx:200): `--group-gap`.
            return div()
                .flex()
                .flex_col()
                .gap(density.group_gap())
                .child(heading())
                .child(alert(t("chperm.error.unread")))
                .into_any_element();
        };
        let ctx = inputs.ctx();
        let mine: Vec<_> = inputs
            .rows
            .iter()
            .filter(|o| o.channel == c.id)
            .copied()
            .collect();
        let entries = perm_entries(&mine, &self.perm_added, &ctx);
        let options = add_options(&entries, &ctx);
        let my_bits = my_channel_bits(&mine, &ctx);
        let label_of = |name: &str, is_everyone: bool| {
            if is_everyone {
                t("chperm.everyone").to_owned()
            } else {
                name.to_owned()
            }
        };

        // `.dw-settings-section`: a column, `--group-gap` apart (the window's density).
        let mut panel = div()
            .flex()
            .flex_col()
            .gap(density.group_gap())
            .child(heading());
        // Task 8: the access picker at the top, the private hint under it while the draft is private.
        let (picker, private) = self.access_picker(c, &inputs, cx);
        panel = panel.child(picker);
        if private {
            // `.d-select__hint`: `--text-sm`, `--fg-3`, wrapped at the dialog body's width.
            panel = panel.child(div().flex().flex_col().children(
                dilla_desktop_ui::text::paragraph(
                    t("chperm.privateHint"),
                    text::SM,
                    dilla_desktop_ui::text::root_line_height(text::SM),
                    color::FG_3,
                    measure,
                ),
            ));
        }
        // The AFK channel accepts no overwrites: no Advanced permissions.
        if afk {
            return panel.into_any_element();
        }
        // Advanced permissions: a disclosure, closed until opened, over the grid and its Custom permissions list.
        let open = self.perm_advanced;
        panel = panel.child(
            div().flex().child(crate::tracked_box(
                "perm-advanced",
                Button::new("perm-advanced-button", t("chperm.advanced"))
                    .variant(ButtonVariant::Ghost)
                    .expanded(open)
                    .on_click(act_click(cx, |this, _, cx| {
                        this.perm_advanced = !this.perm_advanced;
                        cx.notify();
                    })),
            )),
        );
        if !open {
            if let Some(e) = &self.perm_error {
                panel = panel.child(alert(e.clone()));
            }
            return panel.into_any_element();
        }
        // `h4.dw-admin-name`: the user agent's heading, bold at the section's 12px, its 1.33em block margins kept.
        panel = panel.child(
            div().my(px(f32::from(text::UI) * UA_H4_MARGIN_EM)).child(
                line(
                    t("chperm.custom"),
                    text::UI,
                    dilla_desktop_ui::text::root_line_height(text::UI),
                    color::FG,
                )
                .weight(font::WEIGHT_DISPLAY),
            ),
        );
        if entries.is_empty() {
            panel = panel.child(dim(t("chperm.none")));
        }
        // `ul.dw-admin-rows`: `--group-gap` in from the left, its entries `--row-gap` apart; each entry an
        // `li.dw-admin-group`, its row and its grid `--row-gap` apart.
        let mut rows = div()
            .flex()
            .flex_col()
            .pl(density.group_gap())
            .gap(density.row_gap());
        for entry in &entries {
            let key = (entry.kind, entry.target);
            let shown = self.perm_open == Some(key);
            let name = label_of(&entry.name, entry.is_everyone);
            let suffix = format!(
                "{}-{}",
                entry.kind,
                dilla_client::features::server_admin::hex_id(&entry.target)
            );
            // `.dw-admin-row`: `--row-gap` between its parts.
            let mut head = div()
                .flex()
                .items_center()
                .justify_between()
                .gap(density.row_gap())
                .child(crate::tracked_box(
                    track_id(format!("perm-entry-{suffix}")),
                    Button::new(
                        SharedString::from(format!("perm-entry-{suffix}")),
                        if entry.kind == 1 {
                            format!("{name} {}", t("chperm.member"))
                        } else {
                            name.clone()
                        },
                    )
                    .variant(ButtonVariant::Ghost)
                    .expanded(shown)
                    .on_click(act_click(cx, move |this, _, cx| {
                        this.perm_open = if this.perm_open == Some(key) {
                            None
                        } else {
                            Some(key)
                        };
                        cx.notify();
                    })),
                ));
            if !entry.is_everyone {
                head = head.child(
                    Button::new(
                        SharedString::from(format!("perm-remove-{suffix}")),
                        t("chperm.remove"),
                    )
                    .variant(ButtonVariant::Ghost)
                    .disabled(!entry.editable || self.perm_busy)
                    .on_click(act_click(cx, move |this, window, cx| {
                        this.perm_remove(id, key, window, cx)
                    })),
                );
            }
            let mut group = div().flex().flex_col().gap(density.row_gap()).child(head);
            if shown {
                let bot =
                    crate::screens::bot_admin::community_bot_name(&self.state, self.community);
                let groups: Vec<GridGroup> = PERM_GROUPS
                    .iter()
                    .map(|(group, keys)| GridGroup {
                        title: t(&format!("perm.group.{group}")).into(),
                        rows: keys
                            .iter()
                            .filter(|(_, bit)| channel_grid_bits(*bit))
                            .map(|(k, bit)| GridRow {
                                id: SharedString::from((*bit).to_string()),
                                label: t(&format!("perm.{k}")).into(),
                                hint: crate::screens::bot_admin::perm_hint(k, &bot).into(),
                                value: tri_of(entry.allow, entry.deny, *bit).wire(),
                                disabled: !entry.editable || my_bits.is_some_and(|b| b & *bit == 0),
                            })
                            .collect(),
                    })
                    .filter(|g| !g.rows.is_empty())
                    .collect();
                group = group.child(
                    PermissionGrid::new(
                        SharedString::from(format!("perm-grid-{suffix}")),
                        groups,
                        [
                            t("perm.allow").into(),
                            t("perm.inherit").into(),
                            t("perm.deny").into(),
                        ],
                    )
                    .on_change({
                        let view = cx.entity().downgrade();
                        move |bit: &str, value: &str, window: &mut Window, app: &mut App| {
                            let (Ok(bit), Some(value)) =
                                (bit.parse::<u32>(), Tri::from_wire(value))
                            else {
                                return;
                            };
                            let _ = view.update(app, |this, cx| {
                                this.perm_change(id, key, bit, value, window, cx)
                            });
                        }
                    }),
                );
            }
            rows = rows.child(group);
        }
        if !entries.is_empty() {
            panel = panel.child(rows);
        }
        if !options.is_empty() {
            let picked = self
                .perm_choice
                .filter(|c| options.iter().any(|o| (o.kind, o.target) == *c))
                .or_else(|| options.first().map(|o| (o.kind, o.target)));
            let labels: Vec<(String, String)> = options
                .iter()
                .map(|o| {
                    (
                        format!(
                            "{}:{}",
                            o.kind,
                            dilla_client::features::server_admin::hex_id(&o.target)
                        ),
                        label_of(&o.label, o.is_everyone),
                    )
                })
                .collect();
            let pairs: Vec<(&str, &str)> = labels
                .iter()
                .map(|(v, l)| (v.as_str(), l.as_str()))
                .collect();
            let current = picked
                .map(|(k, t)| format!("{k}:{}", dilla_client::features::server_admin::hex_id(&t)))
                .unwrap_or_default();
            panel = panel.child(
                div()
                    .flex()
                    .items_end()
                    // `.dw-admin-row` (ChannelPermissions.tsx:248): `--row-gap`.
                    .gap(density.row_gap())
                    .child(
                        Select::new("perm-add", t("chperm.addLabel"), &pairs, current).on_change(
                            act_value(cx, |this, value, _w, cx| {
                                let mut parts = value.splitn(2, ':');
                                if let (Some(kind), Some(hex)) = (parts.next(), parts.next())
                                    && let (Ok(kind), Some(target)) = (
                                        kind.parse::<u8>(),
                                        dilla_client::features::server_admin::unhex_id(hex),
                                    )
                                {
                                    this.perm_choice = Some((kind, target));
                                }
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        Button::new("perm-add-button", t("chperm.add"))
                            .variant(ButtonVariant::Ghost)
                            .on_click(act_click(cx, move |this, _, cx| {
                                let first = options.first().map(|o| (o.kind, o.target));
                                if let Some(entry) = this
                                    .perm_choice
                                    .filter(|c| options.iter().any(|o| (o.kind, o.target) == *c))
                                    .or(first)
                                {
                                    if !this.perm_added.contains(&entry) {
                                        this.perm_added.push(entry);
                                    }
                                    this.perm_open = Some(entry);
                                    this.perm_choice = None;
                                }
                                cx.notify();
                            })),
                    ),
            );
        }
        if let Some(e) = &self.perm_error {
            panel = panel.child(alert(e.clone()));
        }
        panel.into_any_element()
    }

    fn private_dialog(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (open, channel, make_private) = match self.dialogue {
            Dialogue::PrivateAsk(c, on) => (true, Some(c), on),
            _ => (false, None, true),
        };
        let name = channel
            .and_then(|c| self.state.channel(c))
            .map_or_else(String::new, |c| c.name.clone());
        let server = self.server_name();
        let (title, body, confirm) = if make_private {
            (
                tf("chperm.makePrivate.title", &[("name", &name)]),
                t("chperm.makePrivate.body").to_owned(),
                t("chperm.makePrivate.confirm"),
            )
        } else {
            (
                tf("chperm.makePublic.title", &[("name", &name)]),
                tf("chperm.makePublic.body", &[("server", &server)]),
                t("chperm.makePublic.confirm"),
            )
        };
        ConfirmDialog::new(
            "private-dialog",
            title,
            body,
            confirm,
            t("chperm.busy"),
            t("chperm.cancel"),
        )
        .tone(Tone::Accent)
        .open(open)
        .busy(self.dialogue_busy)
        .error(self.dialogue_error.clone())
        // Task 8: the confirm edits the picker's draft (the Everyone chip off or on); the edit view's Save writes it.
        .on_confirm(act(cx, move |this, window, cx| {
            this.confirm_private(window, cx)
        }))
        .on_close(act(cx, |this, _, cx| {
            if !this.dialogue_busy
                && let Dialogue::PrivateAsk(c, _) = this.dialogue
            {
                this.dialogue = Dialogue::Edit(c);
                this.dialogue_error = None;
                cx.notify();
            }
        }))
        .into_any_element()
    }

    fn delete_dialog(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (open, channel) = match self.dialogue {
            Dialogue::Delete(c) => (true, Some(c)),
            _ => (false, None),
        };
        let c = channel.and_then(|c| self.state.channel(c)).cloned();
        let (kind, name) = c.as_ref().map_or(("Text", String::new()), |c| {
            (
                match c.kind {
                    2 => "Category",
                    1 => "Voice",
                    _ => "Text",
                },
                c.name.clone(),
            )
        });
        let body = match kind {
            "Text" => t("admin.channelDelete.body"),
            "Voice" => t("admin.channelDelete.bodyVoice"),
            _ => t("admin.channelDelete.bodyCategory"),
        };
        ConfirmDialog::new(
            "delete-channel-dialog",
            tf(
                &format!("admin.channelDelete.title{kind}"),
                &[("name", &name)],
            ),
            body,
            t("admin.channelDelete.confirm"),
            t("admin.channelDelete.busy"),
            t("admin.cancel"),
        )
        .open(open)
        .busy(self.dialogue_busy)
        .error(self.dialogue_error.clone())
        .on_confirm(act(cx, move |this, window, cx| {
            if let Dialogue::Delete(c) = this.dialogue {
                this.delete_channel(c, window, cx);
            }
        }))
        .on_close(self.close_dialogue(cx))
        .into_any_element()
    }

    fn category_dialog(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let server = self.server_name();
        let mut body = div().flex().flex_col().gap(layout::SECTION_GAP).child(
            TextField::new(
                "category-name",
                t("admin.category.name"),
                &self.category_name,
            )
            .hint(t("admin.category.hint"))
            .hint_width(DialogKind::Form.body_width(f32::from(window.viewport_size().width)))
            .disabled(self.dialogue_busy),
        );
        if let Some(e) = &self.dialogue_error {
            body = body.child(alert(e.clone()));
        }
        Dialog::new(
            "category-dialog",
            tf("admin.category.title", &[("server", &server)]),
            t("admin.cancel"),
        )
        .open(self.dialogue == Dialogue::Category)
        .kind(DialogKind::Form)
        .body(body)
        .footer(
            Button::new(
                "category-create",
                if self.dialogue_busy {
                    t("admin.category.busy")
                } else {
                    t("admin.category.submit")
                },
            )
            .variant(ButtonVariant::Accent)
            .size(ButtonSize::Dialog)
            .disabled(self.dialogue_busy)
            .on_click(act_click(cx, |this, window, cx| {
                this.create_category(window, cx)
            })),
        )
        .can_close(!self.dialogue_busy)
        .on_close(self.close_dialogue(cx))
        .into_any_element()
    }

    // ---- GIFs ----

    pub(super) fn gifs_section(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let gifs = self.state.server_admin.gifs.get(&self.community).copied();
        let mut out: Vec<AnyElement> =
            vec![section_header(t("workspace.gifs"), None).into_any_element()];
        let (set_row, form): (GifKeyRow<'_>, Option<Vec<&str>>) = match gifs {
            Some(g) if g.on && !self.gif_editing => (
                Some((
                    t("gif.settings.maskedLabel"),
                    &[t("gif.settings.replace"), t("gif.settings.remove")][..],
                )),
                None,
            ),
            Some(g) => (
                None,
                Some(if g.on {
                    vec![t("gif.settings.save"), t("gif.settings.cancel")]
                } else {
                    vec![t("gif.settings.save")]
                }),
            ),
            None => (None, None),
        };
        let mut inner = div()
            .flex()
            .flex_col()
            .gap(layout::GIFS_GAP)
            .w(layout::gifs_column_width(
                t("gif.settings.getKey"),
                set_row,
                form.as_deref(),
            ))
            // Review m9: the web's content-sized track shrinks to a narrow row and its parts wrap; the column never
            // grows past its row.
            .max_w(gpui::relative(1.0))
            .min_w_0();
        // The link is the page's own type (`--text-base`).
        inner = inner.child(line(
            t("gif.settings.getKey"),
            text::BASE,
            dilla_desktop_ui::text::root_line_height(text::BASE),
            color::FG_LINK,
        ));
        match gifs {
            None if self.client.is_some() => {}
            None => {}
            Some(g) => {
                let showing_field = !g.on || self.gif_editing;
                if g.on && !self.gif_editing {
                    inner = inner.child(
                        // The column is this row's own width: it fits on one line.
                        div()
                            .flex()
                            .items_center()
                            .gap(layout::GIFS_FORM_GAP)
                            .child(div().mr(layout::ROW_GAP).child(line(
                                t("gif.settings.maskedLabel"),
                                text::BASE,
                                dilla_desktop_ui::text::root_line_height(text::BASE),
                                color::FG,
                            )))
                            .child(
                                Button::new("gif-replace", t("gif.settings.replace")).on_click(
                                    act_click(cx, |this, _, cx| {
                                        this.gif_editing = true;
                                        this.gif_error = None;
                                        cx.notify();
                                    }),
                                ),
                            )
                            .child(
                                Button::new("gif-remove", t("gif.settings.remove"))
                                    .variant(ButtonVariant::Danger)
                                    .disabled(self.gif_busy)
                                    .on_click(act_click(cx, |this, window, cx| {
                                        this.remove_gif_key(window, cx)
                                    })),
                            ),
                    );
                }
                if showing_field {
                    let mut field = TextField::new("gif-key", t("gif.settings.key"), &self.gif_key);
                    if let Some(e) = &self.gif_error {
                        field = field.error(e.clone());
                    }
                    // `.dw-gifs-settings__form`: the field's 20rem basis takes the line, Save wraps under it.
                    let field = div().w_full().child(field);
                    // The automation build records the field's bounds too (the narrow-body test: the widest part).
                    #[cfg(feature = "automation")]
                    let field = field
                        .relative()
                        .child(crate::automation::bounds_probe("gif-key-field"));
                    let mut form = div()
                        .flex()
                        .flex_wrap()
                        .items_end()
                        .gap(layout::GIFS_FORM_GAP)
                        .child(field)
                        .child(
                            Button::new("gif-save", t("gif.settings.save"))
                                .variant(ButtonVariant::Accent)
                                .disabled(self.gif_busy)
                                .on_click(act_click(cx, |this, window, cx| {
                                    this.save_gif_key(window, cx)
                                })),
                        );
                    if g.on {
                        form = form.child(
                            Button::new("gif-cancel", t("gif.settings.cancel")).on_click(
                                act_click(cx, |this, _, cx| {
                                    this.gif_editing = false;
                                    this.gif_error = None;
                                    cx.notify();
                                }),
                            ),
                        );
                    }
                    inner = inner.child(form);
                } else if let Some(e) = &self.gif_error {
                    inner = inner.child(alert(e.clone()));
                }
                let options: Vec<(&str, &str)> = GifRating::ALL
                    .iter()
                    .map(|r| (r.wire(), t(&format!("gif.rating.{}", r.wire()))))
                    .collect();
                inner = inner.child(
                    Select::new(
                        "gif-rating",
                        t("gif.settings.rating"),
                        &options,
                        g.rating.wire(),
                    )
                    .disabled(self.gif_busy)
                    .on_change(act_value(cx, |this, value, window, cx| {
                        if let Some(r) = GifRating::from_wire(value) {
                            this.pick_rating(r, window, cx);
                        }
                    })),
                );
            }
        }
        // The automation build records the column's bounds (the narrow-body test).
        #[cfg(feature = "automation")]
        {
            inner = inner
                .relative()
                .child(crate::automation::bounds_probe("gif-settings"));
        }
        out.push(
            SettingsRow::new("gif-row", t("gif.settings.title"))
                .hint(t("gif.settings.hint"))
                .layout(Layout::Stacked)
                .child(inner)
                .position(GroupPosition::Only)
                .into_any_element(),
        );
        out
    }

    // ---- Invites ----

    pub(super) fn invites_section(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let access = self.access();
        let manager = access.loaded && access.manage_community;
        let name = self.server_name();
        let (ttl, uses) = model::clamp_choice(self.ttl, self.uses, manager);
        let now = self.clock.now();
        let ttl_options: Vec<(String, &str)> = model::ttl_options(manager)
            .into_iter()
            .map(|(s, key)| (s.to_string(), t(key)))
            .collect();
        let ttl_pairs: Vec<(&str, &str)> =
            ttl_options.iter().map(|(v, l)| (v.as_str(), *l)).collect();
        let uses_options: Vec<(String, String)> = model::uses_options(manager)
            .into_iter()
            .map(|n| (n.to_string(), model::uses_label(n)))
            .collect();
        let uses_pairs: Vec<(&str, &str)> = uses_options
            .iter()
            .map(|(v, l)| (v.as_str(), l.as_str()))
            .collect();

        // Make a link: the two choices, then the action-only row (or the link just made, shown once).
        let expires = t("serverSettings.invites.expires");
        let uses_label = t("serverSettings.invites.uses");
        let mut make_rows: Vec<AnyElement> = vec![
            SettingsRow::new("invite-ttl-row", expires)
                .child(
                    Segmented::new("invite-ttl", &ttl_pairs, ttl.to_string())
                        .settings()
                        .label(expires)
                        .on_change(act_value(cx, |this, value, _w, cx| {
                            if let Ok(v) = value.parse() {
                                this.ttl = v;
                            }
                            cx.notify();
                        })),
                )
                .into_any_element(),
            SettingsRow::new("invite-uses-row", uses_label)
                .child(
                    Segmented::new("invite-uses-choice", &uses_pairs, uses.to_string())
                        .settings()
                        .label(uses_label)
                        .on_change(act_value(cx, |this, value, _w, cx| {
                            if let Ok(v) = value.parse() {
                                this.uses = v;
                            }
                            cx.notify();
                        })),
                )
                .into_any_element(),
        ];
        if let Some(made) = &self.made {
            make_rows.push(
                SettingsRow::new("invite-link", t("serverSettings.invites.link"))
                    .hint(made.note.clone())
                    .layout(Layout::Stacked)
                    // InvitePanel.css:16: the made link rises in (`d-invite-up` over `--duration-slow`, `--ease-out`).
                    .child(dilla_desktop_ui::motion::invite_up_in(
                        div()
                            .flex()
                            .items_center()
                            .gap(settings::CONTROL_GAP)
                            .child(
                                div().flex_1().min_w_0().child(
                                    line(
                                        made.url.clone(),
                                        text::SM,
                                        dilla_desktop_ui::text::root_line_height(text::SM),
                                        color::FG,
                                    )
                                    .ellipsis(),
                                ),
                            )
                            .child(
                                Button::new("invite-copy", t("serverSettings.invites.copy"))
                                    .size(ButtonSize::SettingsRow)
                                    .on_click(act_click(cx, |this, _, cx| this.copy_invite(cx))),
                            ),
                        "invite-made-enter",
                        dilla_desktop_ui::tokens::motion::SLOW,
                        dilla_desktop_ui::tokens::motion::EASE_OUT,
                        cx,
                    ))
                    .into_any_element(),
            );
        } else {
            make_rows.push(
                SettingsRow::new("invite-make-row", t("serverSettings.invites.make"))
                    .layout(Layout::ActionOnly)
                    .child(
                        Button::new(
                            "invite-make",
                            if self.making {
                                t("serverSettings.invites.making")
                            } else {
                                t("serverSettings.invites.make")
                            },
                        )
                        .icon(IconName::Plus)
                        .variant(ButtonVariant::Accent)
                        .size(ButtonSize::SettingsRow)
                        .disabled(self.making)
                        .on_click(act_click(cx, |this, window, cx| {
                            this.make_invite(window, cx)
                        })),
                    )
                    .into_any_element(),
            );
        }
        let mut make = SettingsGroup::new("invites-make", t("settingsRedesign.invites.group.make"))
            .card(make_rows);
        if !manager {
            make = make.footnote(t("serverSettings.invites.managersOnly"));
        }
        let mut blocks = div().flex().flex_col().gap(settings::GROUP_GAP).child(make);
        if let Some((message, is_alert)) = &self.invite_message {
            blocks = blocks.child(if *is_alert {
                alert(message.clone())
            } else {
                dim(message.clone())
            });
        }

        // Active links — n: its note, then the links (each with Revoke, which asks first) or the empty card.
        let invites = self
            .state
            .server_admin
            .invites
            .get(&self.community)
            .cloned();
        let me = self.state.account.user_id;
        let members = self.state.members.get(&self.community).cloned();
        let host = if self.state.server_admin.host.is_empty() {
            self.host.clone()
        } else {
            self.state.server_admin.host.clone()
        };
        let mut active_block = div().flex().flex_col();
        let below = |e: AnyElement| div().mt(settings::NOTE_TO_CARD).child(e);
        // The heading counts the real list; while the links or the members (who made each link) are unread, the
        // heading is the plain group name over a skeleton, never "— 0" over "No active links".
        match (&self.invite_load_error, invites, members) {
            (Some(_), _, _) => {
                active_block = active_block
                    .child(
                        SettingsGroup::new(
                            "invites-active",
                            t("settingsRedesign.invites.group.active"),
                        )
                        .note(t("settingsRedesign.invites.note")),
                    )
                    .child(below(
                        CouldNotLoad::new(
                            "invites-load",
                            t("settingsRedesign.state.couldNotLoad.invites"),
                            t("settingsRedesign.state.retry"),
                            act(cx, |this, window, cx| {
                                this.load_for(ServerSection::Invites, window, cx)
                            }),
                        )
                        .into_any_element(),
                    ));
            }
            (None, Some(invites), Some(members)) => {
                let active = SettingsGroup::new(
                    "invites-active",
                    tf(
                        "settingsRedesign.invites.activeCount",
                        &[("n", &invites.len().to_string())],
                    ),
                )
                .note(t("settingsRedesign.invites.note"));
                if invites.is_empty() {
                    active_block = active_block.child(active).child(below(
                        EmptyCard::new("invites-empty", t("settingsRedesign.invites.empty"))
                            .into_any_element(),
                    ));
                } else {
                    let mut rows: Vec<AnyElement> = Vec::new();
                    for invite in invites {
                        let maker = invite
                            .created_by
                            .and_then(|by| members.iter().find(|m| m.user_id == by))
                            .map_or_else(
                                || t("admin.bans.unknownUser").to_owned(),
                                crate::screens::access_chips::member_name,
                            );
                        let texts = model::invite_texts(&invite, &host, now, &maker);
                        let may_revoke = manager || (me.is_some() && invite.created_by == me);
                        let id = invite.id;
                        let mut row = SettingsRow::new(
                            SharedString::from(format!("invite-row-{}", id.hex())),
                            texts.code,
                        )
                        .hint(texts.meta);
                        if may_revoke {
                            row = row.child(
                                Button::new(
                                    SharedString::from(format!("revoke-{}", id.hex())),
                                    t("serverSettings.invites.revoke"),
                                )
                                .a11y_name(texts.revoke)
                                .variant(ButtonVariant::Danger)
                                .size(ButtonSize::SettingsRow)
                                .disabled(self.busy_invite.is_some())
                                .on_click(act_click(cx, move |this, _, cx| {
                                    this.ask_revoke(id, cx)
                                })),
                            );
                        }
                        // InvitePanel.css:27: each row rises in (`d-invite-up` over `--duration-slow`, `--ease-out`)
                        // when it joins the list.
                        rows.push(
                            dilla_desktop_ui::motion::invite_up_in(
                                div().w_full().child(row),
                                SharedString::from(format!("invite-row-enter-{}", id.hex())),
                                dilla_desktop_ui::tokens::motion::SLOW,
                                dilla_desktop_ui::tokens::motion::EASE_OUT,
                                cx,
                            )
                            .into_any_element(),
                        );
                    }
                    active_block = active_block.child(active.card(rows));
                }
            }
            _ => {
                active_block = active_block
                    .child(
                        SettingsGroup::new(
                            "invites-active",
                            t("settingsRedesign.invites.group.active"),
                        )
                        .note(t("settingsRedesign.invites.note")),
                    )
                    .child(below(
                        Skeleton::new(
                            "invites-loading",
                            2,
                            t("settingsRedesign.state.loading.invites"),
                        )
                        .into_any_element(),
                    ));
            }
        }
        blocks = blocks.child(active_block);

        let section = Section::new(section_head(
            t("settingsRedesign.nav.group.people"),
            t("admin.invites.title"),
            tf("settingsRedesign.invites.intro", &[("server", &name)]),
        ))
        .block(blocks);
        vec![
            section.into_div().into_any_element(),
            self.revoke_dialog(cx),
        ]
    }

    /// The revoke confirm (README §7): danger, focus on Cancel, the new copy.
    fn revoke_dialog(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let open = match self.dialogue {
            Dialogue::Revoke(id) => Some(id),
            _ => None,
        };
        ConfirmDialog::new(
            "revoke-dialog",
            t("settingsRedesign.invites.revoke.title"),
            t("settingsRedesign.invites.revoke.body"),
            t("settingsRedesign.invites.revoke.confirm"),
            t("settingsRedesign.invites.revoke.confirm"),
            t("admin.cancel"),
        )
        .tone(Tone::Danger)
        .open(open.is_some())
        .busy(self.dialogue_busy)
        .error(self.dialogue_error.clone())
        .on_confirm(act(cx, move |this, window, cx| {
            if let Some(id) = open {
                this.revoke_invite(id, window, cx);
            }
        }))
        .on_close(self.close_dialogue(cx))
        .into_any_element()
    }

    // ---- New members (Welcome messages and Join roles) ----

    /// New members (the settings redesign): the section's header and the way to the Bot's setup once, then the Welcome
    /// page and the Join role page, each as its own section drew it, on its own draft. The join-role group needs Manage
    /// roles besides the section's Manage server ([`super::join_role_permitted`]): without it the group is not drawn, as
    /// Join roles was not offered (the reason it shows instead comes later).
    pub(super) fn new_members_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        // Each panel carries its own heading.
        let mut out: Vec<AnyElement> = vec![
            section_header(
                crate::screens::settings_map::label(
                    crate::slots::SectionId::Server(ServerSection::NewMembers),
                    false,
                ),
                None,
            )
            .into_any_element(),
        ];
        // BotSection.tsx: the way to the Bot's setup until it is ready.
        let ready = self
            .state
            .bot_admin
            .installation
            .get(&self.community)
            .is_some_and(|i| i.state == 3);
        if !ready {
            out.push(
                div()
                    .flex()
                    .pb(layout::SECTION_GAP)
                    .child(
                        Button::new("bot-setup", t("workspace.botSetup")).on_click(act_click(
                            cx,
                            |this, _, cx| {
                                cx.emit(super::BodyEvent::OpenSection(ServerSection::Bot));
                                let _ = this;
                            },
                        )),
                    )
                    .into_any_element(),
            );
        }
        // The Welcome and Join role groups are where `…/settings/welcome` and `…/settings/joinRoles` open (ruling R6).
        use crate::screens::settings_reveal::RevealTarget;
        out.push(RevealTarget::block("welcome", self.welcome_panel(window, cx)).into_any_element());
        if super::join_role_permitted(&self.access()) {
            out.push(
                div()
                    .pt(layout::SECTION_GAP)
                    .child(RevealTarget::block("join-role", self.join_role_panel(cx)))
                    .into_any_element(),
            );
        }
        out
    }

    /// BotSection.tsx's `page === 'joinRoles'` section: its heading, the honest note, why it cannot be set (no ready Bot,
    /// no Manage roles), the refusal, the read in flight, and the role select once the Bot is ready.
    fn join_role_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let access = self.access();
        let d = self.join_role.borrow().clone();
        let para = |key: &str| {
            line(
                t(key),
                text::BASE,
                dilla_desktop_ui::text::root_line_height(text::BASE),
                color::FG_2,
            )
        };
        let size = px(f32::from(text::BASE) * UA_H3_EM);
        let mut panel = div()
            .flex()
            .flex_col()
            .child(
                line(
                    t("admin.bot.joinRole.title"),
                    size,
                    dilla_desktop_ui::text::root_line_height(size),
                    color::FG,
                )
                .weight(font::WEIGHT_DISPLAY),
            )
            .child(para("admin.bot.joinRole.honest"));
        // w2-bot-review I-D1: Manage Server and Manage Roles both, to read, pick and save.
        let permitted = super::join_role_permitted(&access);
        self.join_role.borrow_mut().permitted = permitted;
        if d.loaded == Some(None) && d.error.is_none() && permitted {
            panel = panel.child(para("admin.bot.joinRole.requiresBot"));
        }
        if access.loaded && !permitted {
            panel = panel.child(para("admin.bot.joinRole.requiresBot"));
        }
        if let (Some(_), Some(e), true) = (d.loaded, &d.error, permitted) {
            panel = panel.child(alert(e.clone()));
        }
        if d.loaded.is_none() {
            panel = panel.child(para("admin.bot.loading"));
        }
        if let Some(setting) = d.setting()
            && self.join_role_ready(&setting)
            && permitted
        {
            // `joinRoleCandidates`: every role above @everyone this person may hand out (the owner any, else below their
            // top role).
            let mut roles: Vec<_> = self
                .state
                .roles
                .roles_of(self.community)
                .iter()
                .filter(|r| r.position > 0 && (access.owner || u64::from(r.position) < access.top))
                .cloned()
                .collect();
            roles.sort_by(|a, b| b.position.cmp(&a.position).then(a.id.cmp(&b.id)));
            let values: Vec<(String, String)> =
                std::iter::once((String::new(), t("admin.bot.joinRole.none").to_owned()))
                    .chain(roles.iter().map(|r| (hex_id(&r.id), r.name.clone())))
                    .collect();
            let options: Vec<(&str, &str)> = values
                .iter()
                .map(|(v, l)| (v.as_str(), l.as_str()))
                .collect();
            let current = d.value.map(|r| hex_id(&r)).unwrap_or_default();
            let draft = self.join_role.clone();
            let select = Select::new(
                "join-role",
                t("admin.bot.joinRole.label"),
                &options,
                current,
            )
            .bare()
            .disabled(d.busy)
            .on_change(act_value(cx, move |_, value, _, cx| {
                let mut d = draft.borrow_mut();
                d.value = parse_id(value);
                d.error = None;
                drop(d);
                cx.notify();
            }));
            let control = div().w_full().child(select);
            #[cfg(feature = "automation")]
            let control = control
                .relative()
                .child(crate::automation::bounds_probe("join-role-select"));
            panel = panel.child(
                SettingsRow::new("join-role-row", t("admin.bot.joinRole.label"))
                    .child(control)
                    .position(GroupPosition::Only),
            );
        }
        panel.into_any_element()
    }

    // ---- Danger ----

    pub(super) fn danger_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let field_w = DialogKind::Confirm.body_width(f32::from(window.viewport_size().width));
        let access = self.access();
        let owner = access.owner;
        let name = self.server_name();
        let me = self.state.account.user_id;
        let others: Vec<_> = self
            .state
            .members
            .get(&self.community)
            .map(|ms| {
                ms.iter()
                    .filter(|m| Some(m.user_id) != me && m.kind == 0)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let members_known = self.state.members.contains_key(&self.community);
        let title = t(if owner {
            "settingsRedesign.nav.ownership"
        } else {
            "settingsRedesign.nav.leave"
        });
        let mut rows: Vec<AnyElement> = Vec::new();
        if owner {
            // Hand over: off, with the reason, while there is nobody to hand the server to.
            let nobody = others.is_empty();
            let mut hand = SettingsRow::new("transfer-row", t("settingsRedesign.danger.handOver"))
                .hint(t("settingsRedesign.danger.handOverHint"))
                .child(
                    Button::new("transfer-open", t("settingsRedesign.danger.handOverButton"))
                        .variant(ButtonVariant::Danger)
                        .size(ButtonSize::SettingsRow)
                        .disabled(nobody)
                        .on_click(act_click(cx, |this, window, cx| {
                            this.open_typed(Dialogue::Transfer, window, cx)
                        })),
                );
            if nobody && members_known {
                hand = hand.reason(t("admin.transfer.none").into());
            }
            rows.push(hand.into_any_element());
            rows.push(
                SettingsRow::new("delete-row", t("settingsRedesign.danger.delete"))
                    .hint(t("settingsRedesign.danger.deleteHint"))
                    .child(
                        Button::new("delete-open", t("settingsRedesign.danger.delete"))
                            .variant(ButtonVariant::Danger)
                            .size(ButtonSize::SettingsRow)
                            .on_click(act_click(cx, |this, window, cx| {
                                this.open_typed(Dialogue::DeleteServer, window, cx)
                            })),
                    )
                    .into_any_element(),
            );
        } else {
            rows.push(
                SettingsRow::new(
                    "leave-row",
                    tf("settingsRedesign.danger.leave", &[("server", &name)]),
                )
                .hint(t("settingsRedesign.danger.leaveHint"))
                .child(crate::tracked_focus(
                    "server-settings-leave",
                    &self.leave_focus,
                    Button::new("leave-open", t("settingsRedesign.danger.leaveButton"))
                        .focus_handle(&self.leave_focus)
                        .variant(ButtonVariant::Danger)
                        .size(ButtonSize::SettingsRow)
                        .on_click(act_click(cx, |this, _, cx| {
                            this.dialogue = Dialogue::Leave;
                            this.dialogue_error = None;
                            cx.notify();
                        })),
                ))
                .into_any_element(),
            );
        }
        let intro = if owner {
            tf("settingsRedesign.danger.introOwner", &[("server", &name)])
        } else {
            tf("settingsRedesign.danger.introLeave", &[("server", &name)])
        };
        let section = Section::new(section_head(
            t("settingsRedesign.nav.group.server"),
            title,
            intro,
        ))
        .block(
            SettingsGroup::new("danger-zone", t("settingsRedesign.danger.group"))
                .danger(true)
                .card(rows),
        );
        let mut out: Vec<AnyElement> = vec![section.into_div().into_any_element()];
        out.push(self.leave_dialog(&name, cx));
        out.push(self.delete_server_dialog(&name, field_w, cx));
        out.push(self.transfer_dialog(&name, &others, field_w, cx));
        out
    }

    fn typed_field(&self, label: &str, width: f32, cx: &App) -> TextField {
        let typed = self.typed.read(cx).value().to_string();
        let mut field =
            TextField::new("typed-name", label.to_owned(), &self.typed).hint_width(width);
        if !typed.is_empty() && nfc(&typed) != nfc(&self.server_name()) {
            field = field.hint(t("admin.delete.mismatch"));
        }
        field
    }

    fn matches_name(&self, cx: &App) -> bool {
        nfc(&self.typed.read(cx).value()) == nfc(&self.server_name())
    }

    fn delete_server_dialog(
        &mut self,
        name: &str,
        field_w: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let fields = self.typed_field(t("admin.delete.confirmName"), field_w, cx);
        ConfirmDialog::new(
            "delete-server-dialog",
            tf("admin.delete.title", &[("server", name)]),
            tf("admin.delete.body", &[("server", name)]),
            t("admin.delete.confirm"),
            t("admin.delete.busy"),
            t("admin.cancel"),
        )
        .tone(Tone::Danger)
        .open(self.dialogue == Dialogue::DeleteServer)
        .busy(self.dialogue_busy)
        .error(self.dialogue_error.clone())
        .can_confirm(self.matches_name(cx))
        // README §7 rule 3: in a dialog with a field, the focus starts in the field.
        .fields(fields, Some(&self.typed.focus_handle(cx)))
        .on_confirm(act(cx, |this, window, cx| this.delete_server(window, cx)))
        .on_close(self.close_dialogue(cx))
        .into_any_element()
    }

    fn transfer_dialog(
        &mut self,
        name: &str,
        others: &[dilla_client::state::Member],
        field_w: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chosen = others
            .iter()
            .find(|m| Some(m.user_id) == self.transfer_to)
            .or(others.first())
            .cloned();
        let options: Vec<(String, String)> = others
            .iter()
            .map(|m| (m.user_id.hex(), shown_name(m)))
            .collect();
        let pairs: Vec<(&str, &str)> = options
            .iter()
            .map(|(v, l)| (v.as_str(), l.as_str()))
            .collect();
        let fields = div()
            .flex()
            .flex_col()
            .gap(layout::SECTION_GAP)
            .child(
                Select::new(
                    "transfer-member",
                    t("admin.transfer.member"),
                    &pairs,
                    chosen.as_ref().map(|m| m.user_id.hex()).unwrap_or_default(),
                )
                .on_change(act_value(cx, |this, value, _w, cx| {
                    this.transfer_to = this
                        .state
                        .members
                        .get(&this.community)
                        .and_then(|ms| ms.iter().find(|m| m.user_id.hex() == value))
                        .map(|m| m.user_id);
                    this.dialogue_error = None;
                    cx.notify();
                })),
            )
            .child(self.typed_field(t("admin.transfer.confirmName"), field_w, cx));
        let can = self.matches_name(cx) && chosen.is_some();
        ConfirmDialog::new(
            "transfer-dialog",
            tf("admin.transfer.title", &[("server", name)]),
            tf("admin.transfer.body", &[("server", name)]),
            t("admin.transfer.confirm"),
            t("admin.transfer.busy"),
            t("admin.cancel"),
        )
        .tone(Tone::Danger)
        .open(self.dialogue == Dialogue::Transfer)
        .busy(self.dialogue_busy)
        .error(self.dialogue_error.clone())
        .can_confirm(can)
        // README §7 rule 3: the focus starts in the field the confirm waits for (the typed name).
        .fields(fields, Some(&self.typed.focus_handle(cx)))
        .on_confirm(act(cx, move |this, window, cx| {
            let to = chosen.as_ref().map(|m| (m.user_id, shown_name(m)));
            if let Some((id, name)) = to {
                this.transfer(id, name, window, cx);
            }
        }))
        .on_close(self.close_dialogue(cx))
        .into_any_element()
    }
}

/// A role id as a select's value: 32 lower-case hex digits.
fn hex_id(id: &[u8; 16]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

/// A select's value as a role id (`""`, "No role", is none).
pub(in crate::screens::server_settings) fn parse_id(value: &str) -> Option<[u8; 16]> {
    dilla_client::features::server_admin::unhex_id(value)
}

/// A `Select`'s or `Segmented`'s change handler on the settings' own entity.
pub(in crate::screens::server_settings) fn act_value(
    cx: &Context<Body>,
    f: impl Fn(&mut Body, &str, &mut Window, &mut Context<Body>) + 'static,
) -> impl Fn(&str, &mut Window, &mut App) + 'static {
    let view = cx.entity().downgrade();
    move |value, window, app| {
        let _ = view.update(app, |this, cx| f(this, value, window, cx));
    }
}

/// [`act_bool`] for a handler that needs the window.
fn act_bool_in(
    cx: &Context<Body>,
    f: impl Fn(&mut Body, bool, &mut Window, &mut Context<Body>) + 'static,
) -> impl Fn(bool, &mut Window, &mut App) + 'static {
    let view = cx.entity().downgrade();
    move |value, window, app| {
        let _ = view.update(app, |this, cx| f(this, value, window, cx));
    }
}

/// A `Toggle`'s change handler.
fn act_bool(
    cx: &Context<Body>,
    f: impl Fn(&mut Body, bool, &mut Context<Body>) + 'static,
) -> impl Fn(bool, &mut Window, &mut App) + 'static {
    let view = cx.entity().downgrade();
    move |value, _window, app| {
        let _ = view.update(app, |this, cx| f(this, value, cx));
    }
}
