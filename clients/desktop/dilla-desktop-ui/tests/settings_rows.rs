//! Task 2 of the settings redesign: the row family, groups, states and controls, laid out in a test window and measured
//! against METRICS.md (CSS px = GPUI px; the test window is at scale 1).

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use dilla_desktop_ui::IconName;
use dilla_desktop_ui::a11y::{announcement_seq, last_announcement};
use dilla_desktop_ui::components::action_menu::MenuItem;
use dilla_desktop_ui::components::button::{Button, ButtonSize};
use dilla_desktop_ui::components::confirm_dialog::Tone;
use dilla_desktop_ui::components::icon_button::{IconButton, IconButtonSize};
use dilla_desktop_ui::components::segmented::Segmented;
use dilla_desktop_ui::components::select::Select;
use dilla_desktop_ui::components::settings::group::{
    Card, SettingsGroup, card, card_edge, heading_ink,
};
use dilla_desktop_ui::components::settings::row::{
    Layout, Leading, RowStatus, SettingsRow, hint_color,
};
use dilla_desktop_ui::components::settings::states::{EmptyCard, Skeleton};
use dilla_desktop_ui::components::toggle::{Fit, Toggle};
use dilla_desktop_ui::metrics::focus_ring;
use dilla_desktop_ui::tokens::{color, motion, radius};
use gpui::{
    AnyElement, App, Bounds, Context, InteractiveElement, IntoElement, ParentElement, Pixels,
    Render, Styled, TestAppContext, VisualTestContext, Window, div, px,
};

type Build = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// A window whose content is whatever `build` returns each frame.
struct Host(Build);

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(720.0))
            .flex()
            .flex_col()
            .child((self.0)(window, cx))
    }
}

fn open(
    cx: &mut TestAppContext,
    build: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
) -> &mut VisualTestContext {
    cx.update(dilla_desktop_ui::theme::install);
    let (_, vcx) = cx.add_window_view(move |_, _| Host(Rc::new(build)));
    redraw(vcx);
    vcx
}

fn redraw(vcx: &mut VisualTestContext) {
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn at(vcx: &mut VisualTestContext, name: &'static str) -> Bounds<Pixels> {
    vcx.debug_bounds(name)
        .unwrap_or_else(|| panic!("{name} was not painted"))
}

/// Enter pressed and released on the focused element (the harness's keystroke is only the key down, and GPUI clicks a
/// focused element on the key up).
fn press_enter(vcx: &mut VisualTestContext) {
    vcx.simulate_keystrokes("enter");
    vcx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").expect("a keystroke"),
    });
    vcx.run_until_parked();
}

fn f(p: Pixels) -> f32 {
    f32::from(p)
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.51
}

/// A control box: a `w` x `h` block named for the test.
fn block(name: &'static str, w: f32, h: f32) -> AnyElement {
    div()
        .debug_selector(move || name.to_owned())
        .w(px(w))
        .h(px(h))
        .into_any_element()
}

/// One node of the a11y tree: id, role, label and bounds in logical px (x0, y0, x1, y1).
type Node = (u64, String, String, [f32; 4]);

/// The a11y tree of the last frame, and the id of the focused node.
fn tree(vcx: &mut VisualTestContext) -> (Vec<Node>, u64) {
    vcx.update(|window, cx| {
        window.activate_a11y_for_test();
        window.refresh();
        window.draw(cx).clear(cx);
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = f64::from(window.scale_factor());
        let update = window.a11y_tree_update().expect("a frame with a11y on");
        let nodes = update
            .nodes
            .iter()
            .map(|(id, n)| {
                let b = n.bounds().map_or([0.0; 4], |r| {
                    [
                        (r.x0 / scale) as f32,
                        (r.y0 / scale) as f32,
                        (r.x1 / scale) as f32,
                        (r.y1 / scale) as f32,
                    ]
                });
                (
                    id.0,
                    format!("{:?}", n.role()),
                    n.label().unwrap_or_default().to_owned(),
                    b,
                )
            })
            .collect();
        (nodes, update.focus.0)
    })
}

fn named(nodes: &[Node], role: &str, label: &str) -> Option<Node> {
    nodes
        .iter()
        .find(|(_, r, l, _)| r == role && l == label)
        .cloned()
}

// Rows -----------------------------------------------------------------------------------------------------------------

#[gpui::test]
fn row_is_58_high_with_13_16_padding(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| {
        SettingsRow::new("r", "Server name").into_any_element()
    });
    let row = at(vcx, "settings-row-r");
    assert!(close(f(row.size.height), 58.0), "{:?}", row.size);
    let label = at(vcx, "settings-row-r-label");
    assert!(
        close(f(label.left() - row.left()), 16.0),
        "the label is 16 from the left"
    );
    // A tall control shows the 13px padding: 13 + 40 + 13.
    let vcx2 = open(cx, |_, _| {
        SettingsRow::new("r2", "Server name")
            .child(block("c", 40.0, 40.0))
            .into_any_element()
    });
    let row = at(vcx2, "settings-row-r2");
    assert!(close(f(row.size.height), 66.0), "{:?}", row.size);
    assert!(close(f(at(vcx2, "c").top() - row.top()), 13.0));
}

#[gpui::test]
fn row_with_hint_is_about_65(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| {
        SettingsRow::new("r", "Server name")
            .hint("Everyone in the server can read it.")
            .into_any_element()
    });
    let row = at(vcx, "settings-row-r");
    let h = f(row.size.height);
    assert!((64.0..=66.0).contains(&h), "{h}");
    let label = at(vcx, "settings-row-r-label");
    let hint = at(vcx, "settings-row-r-hint");
    assert!(
        close(f(hint.top() - label.bottom()), 2.0),
        "{label:?} {hint:?}"
    );
    assert!(f(hint.size.width) <= 460.0);
    // A long hint wraps at 460.
    let vcx = open(cx, |_, _| {
        SettingsRow::new("long", "Name")
            .hint("x ".repeat(120))
            .into_any_element()
    });
    assert!(f(at(vcx, "settings-row-long-hint").size.width) <= 460.0);
}

#[gpui::test]
fn row_text_to_control_gap_is_20_and_controls_8_apart(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| {
        SettingsRow::new("r", "Name")
            .child(block("c1", 60.0, 30.0))
            .child(block("c2", 60.0, 30.0))
            .into_any_element()
    });
    let (c1, c2) = (at(vcx, "c1"), at(vcx, "c2"));
    assert!(close(f(c2.left() - c1.right()), 8.0));
    let text = at(vcx, "settings-row-r-text");
    assert!(close(f(c1.left() - text.right()), 20.0), "{text:?} {c1:?}");
    let row = at(vcx, "settings-row-r");
    assert!(close(f(row.right() - c2.right()), 16.0));
}

#[gpui::test]
fn stacked_row_pads_14_16_16_and_puts_control_10_under(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| {
        SettingsRow::new("r", "Description")
            .layout(Layout::Stacked)
            .child(block("field", 200.0, 38.0))
            .into_any_element()
    });
    let row = at(vcx, "settings-row-r");
    let label = at(vcx, "settings-row-r-label");
    let field = at(vcx, "field");
    assert!(close(f(label.top() - row.top()), 14.0), "{row:?} {label:?}");
    assert!(close(f(label.left() - row.left()), 16.0));
    assert!(
        close(f(field.top() - label.bottom()), 10.0),
        "{label:?} {field:?}"
    );
    assert!(close(f(row.bottom() - field.bottom()), 16.0));
}

#[gpui::test]
fn tight_row_is_46_with_weight_400(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| {
        SettingsRow::new("r", "general")
            .layout(Layout::Tight)
            .into_any_element()
    });
    assert!(close(f(at(vcx, "settings-row-r").size.height), 46.0));
    assert_eq!(Layout::Tight.label_weight(), gpui::FontWeight(400.0));
    assert_eq!(Layout::Inline.label_weight(), gpui::FontWeight(600.0));
    // Padding 8 / 10 / 8 / 16: a 36px control sits 8 under the top and 10 from the right.
    let vcx = open(cx, |_, _| {
        SettingsRow::new("t", "general")
            .layout(Layout::Tight)
            .child(block("c", 40.0, 36.0))
            .into_any_element()
    });
    let (row, c) = (at(vcx, "settings-row-t"), at(vcx, "c"));
    assert!(close(f(c.top() - row.top()), 8.0));
    assert!(close(f(row.right() - c.right()), 10.0));
}

#[gpui::test]
fn action_only_row_left_aligns_its_button(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| {
        SettingsRow::new("r", "Sign out everywhere")
            .layout(Layout::ActionOnly)
            .child(block("b", 120.0, 30.0))
            .into_any_element()
    });
    let (row, b) = (at(vcx, "settings-row-r"), at(vcx, "b"));
    assert!(close(f(b.left() - row.left()), 16.0), "{row:?} {b:?}");
    assert!(close(f(b.top() - row.top()), 12.0));
    assert!(close(f(row.size.height), 54.0));
}

#[gpui::test]
fn leading_pictures_sit_20_before_the_text(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| {
        SettingsRow::new("r", "Ada")
            .leading(Leading::Picture(block("pic", 10.0, 10.0)))
            .into_any_element()
    });
    let (pic, label) = (at(vcx, "pic"), at(vcx, "settings-row-r-label"));
    // The 44px picture slot at the row's 16px padding, then 20.
    assert!(
        close(f(label.left()), 16.0 + 44.0 + 20.0),
        "{pic:?} {label:?}"
    );
    assert!(
        close(f(pic.left()), 16.0 + 17.0),
        "centred in its slot: {pic:?}"
    );
}

#[gpui::test]
fn saved_slot_sits_8_left_of_control_and_hides_after_1800ms(cx: &mut TestAppContext) {
    let since = Instant::now();
    let vcx = open(cx, move |_, _| {
        SettingsRow::new("r", "Name")
            .status(RowStatus::Saved {
                since,
                label: "Saved".into(),
            })
            .child(block("c", 60.0, 30.0))
            .into_any_element()
    });
    let (slot, control) = (at(vcx, "settings-saved-r-saved"), at(vcx, "c"));
    assert!(
        close(f(control.left() - slot.right()), 8.0),
        "{slot:?} {control:?}"
    );
    // Said once, politely.
    let seq = vcx.update(|window, cx| {
        assert_eq!(last_announcement(window, cx).as_deref(), Some("Saved"));
        announcement_seq(window, cx)
    });
    redraw(vcx);
    assert_eq!(
        vcx.update(|w, cx| announcement_seq(w, cx)),
        seq,
        "not per frame"
    );

    vcx.executor().advance_clock(Duration::from_millis(1799));
    redraw(vcx);
    assert!(
        vcx.debug_bounds("settings-saved-r-saved").is_some(),
        "still visible at 1799"
    );
    vcx.executor().advance_clock(Duration::from_millis(1));
    redraw(vcx);
    assert!(
        vcx.debug_bounds("settings-saved-r-saved").is_some(),
        "fading from 1800"
    );
    vcx.executor().advance_clock(Duration::from_millis(220));
    redraw(vcx);
    assert!(
        vcx.debug_bounds("settings-saved-r-saved").is_none(),
        "gone at 2020"
    );
    assert_eq!(vcx.update(|w, cx| announcement_seq(w, cx)), seq);
}

#[gpui::test]
fn saved_slot_has_no_fade_under_reduced_motion(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let since = Instant::now();
    let vcx = open(cx, move |_, _| {
        SettingsRow::new("r", "Name")
            .status(RowStatus::Saved {
                since,
                label: "Saved".into(),
            })
            .into_any_element()
    });
    vcx.executor().advance_clock(Duration::from_millis(1799));
    redraw(vcx);
    assert!(vcx.debug_bounds("settings-saved-r-saved").is_some());
    vcx.executor().advance_clock(Duration::from_millis(1));
    redraw(vcx);
    assert!(
        vcx.debug_bounds("settings-saved-r-saved").is_none(),
        "gone at 1800 with no 220 ms fade"
    );
}

#[gpui::test]
fn failed_status_replaces_hint_in_danger_with_try_again(cx: &mut TestAppContext) {
    let retried = Rc::new(Cell::new(0));
    let seen = retried.clone();
    let vcx = open(cx, move |_, _| {
        let seen = seen.clone();
        SettingsRow::new("r", "Name")
            .hint("The ordinary hint")
            .status(RowStatus::Failed {
                message: "Couldn’t save that. It is back to Ada.".into(),
                retry_label: "Try again".into(),
                on_retry: Rc::new(move |_, _| seen.set(seen.get() + 1)),
            })
            .into_any_element()
    });
    assert_eq!(hint_color(true, false), color::DANGER);
    let (nodes, _) = tree(vcx);
    assert!(
        named(&nodes, "Button", "Try again").is_some(),
        "a Try again button"
    );
    // The hint is the failure, not the ordinary text.
    let hint = at(vcx, "settings-row-r-hint");
    assert!(f(hint.size.height) >= 17.0);
    // Tab reaches it, and Enter retries.
    vcx.update(|window, cx| window.focus_next(cx));
    redraw(vcx);
    let (nodes, focus) = tree(vcx);
    let button = named(&nodes, "Button", "Try again").expect("the button");
    assert_eq!(focus, button.0, "Tab lands on Try again");
    press_enter(vcx);
    assert_eq!(retried.get(), 1, "Enter on Try again retries");
}

#[gpui::test]
fn reason_replaces_hint_in_warn(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| {
        SettingsRow::new("r", "Desktop alerts")
            .hint("The ordinary hint")
            .reason("Off because your system blocks them.".into())
            .into_any_element()
    });
    assert_eq!(hint_color(false, true), color::WARN);
    let (nodes, _) = tree(vcx);
    assert!(
        nodes.iter().any(|(_, _, l, _)| l == "Desktop alerts"),
        "the row is named by its label"
    );
    assert!(vcx.debug_bounds("settings-row-r-hint").is_some());
}

#[gpui::test]
fn menu_draws_a_visible_named_dots_button(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| {
        SettingsRow::new("r", "Ada")
            .menu(
                "Ada",
                vec![MenuItem::new("remove", "Remove")],
                Some("Actions for Ada"),
                |_, _, _| {},
            )
            .into_any_element()
    });
    let more = at(vcx, "settings-row-r-more");
    assert!(
        close(f(more.size.width), 30.0) && close(f(more.size.height), 30.0),
        "{more:?}"
    );
    let (nodes, _) = tree(vcx);
    let b = named(&nodes, "Button", "Actions for Ada")
        .expect("a named button")
        .3;
    assert!(
        close(b[2] - b[0], 30.0) && close(b[3] - b[1], 30.0),
        "{b:?}"
    );
}

#[gpui::test]
fn menu_opens_with_enter_on_the_dots_button(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| {
        SettingsRow::new("r", "Ada")
            .menu(
                "Ada",
                vec![
                    MenuItem::new("remove", "Remove"),
                    MenuItem::new("edit", "Edit"),
                ],
                Some("Actions for Ada"),
                |_, _, _| {},
            )
            .into_any_element()
    });
    // The row is the first tab stop, the button the second.
    for _ in 0..2 {
        vcx.update(|window, cx| window.focus_next(cx));
    }
    redraw(vcx);
    press_enter(vcx);
    redraw(vcx);
    assert!(
        vcx.debug_bounds("menu-item-remove").is_some(),
        "the menu opened"
    );
    // The popup rises 8px as it enters; wait the entrance out.
    vcx.executor().advance_clock(Duration::from_millis(400));
    redraw(vcx);
    let more = at(vcx, "settings-row-r-more");
    let (nodes, _) = tree(vcx);
    let menu = named(&nodes, "Menu", "Actions for Ada")
        .expect("the menu")
        .3;
    assert!(close(menu[1] - f(more.top()), 34.0), "{menu:?} {more:?}");
    assert!(
        close(menu[2], f(more.right())),
        "right edges align: {menu:?} {more:?}"
    );
}

// Groups ---------------------------------------------------------------------------------------------------------------

fn rows(n: usize) -> Vec<AnyElement> {
    (0..n)
        .map(|i| SettingsRow::new(format!("row-{i}"), "Row").into_any_element())
        .collect()
}

#[gpui::test]
fn group_heading_to_card_is_8_note_6_and_10(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| {
        SettingsGroup::new("g", "Password")
            .card(rows(1))
            .into_any_element()
    });
    let (head, card) = (
        at(vcx, "settings-heading-g"),
        at(vcx, "settings-card-g-card-0"),
    );
    assert!(close(f(head.size.height), 22.0), "{head:?}");
    assert!(
        close(f(card.top() - head.bottom()), 8.0),
        "{head:?} {card:?}"
    );

    let vcx = open(cx, |_, _| {
        SettingsGroup::new("n", "Password")
            .note("A note under the heading.")
            .card(rows(1))
            .into_any_element()
    });
    let (head, note, card) = (
        at(vcx, "settings-heading-n"),
        at(vcx, "settings-note-n-note"),
        at(vcx, "settings-card-n-card-0"),
    );
    assert!(
        close(f(note.top() - head.bottom()), 6.0),
        "{head:?} {note:?}"
    );
    assert!(
        close(f(card.top() - note.bottom()), 10.0),
        "{note:?} {card:?}"
    );
}

#[gpui::test]
fn two_cards_in_a_group_are_12_apart(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| {
        SettingsGroup::new("g", "Devices")
            .card(rows(1))
            .card(rows(2))
            .footnote("A footnote.")
            .into_any_element()
    });
    let (a, b) = (
        at(vcx, "settings-card-g-card-0"),
        at(vcx, "settings-card-g-card-1"),
    );
    assert!(close(f(b.top() - a.bottom()), 12.0), "{a:?} {b:?}");
    let foot = at(vcx, "settings-footnote-g-footnote");
    assert!(close(f(foot.top() - b.bottom()), 10.0), "{b:?} {foot:?}");
}

#[gpui::test]
fn card_has_radius_10_and_dividers_between_rows(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| card("c", rows(3)).into_any_element());
    // 3 x 58, two 1px dividers, the 2px edge.
    assert!(close(f(at(vcx, "settings-card-c").size.height), 178.0));
    let vcx = open(cx, |_, _| card("one", rows(1)).into_any_element());
    assert!(close(f(at(vcx, "settings-card-one").size.height), 60.0));
    assert_eq!(radius::XL, px(10.0));
}

#[gpui::test]
fn danger_group_has_danger_heading_and_border(cx: &mut TestAppContext) {
    assert_eq!(heading_ink(true), color::DANGER);
    assert_eq!(heading_ink(false), color::FG_2);
    assert_eq!(card_edge(true), color::DANGER_BORDER);
    assert_eq!(card_edge(false), color::HAIRLINE_2);
    // A danger group lays out like any other, and a danger Card draws.
    let vcx = open(cx, |_, _| {
        SettingsGroup::new("d", "Danger zone")
            .danger(true)
            .card(rows(1))
            .into_any_element()
    });
    assert!(vcx.debug_bounds("settings-card-d-card-0").is_some());
    let vcx = open(cx, |_, _| {
        Card::new("dc", rows(1)).danger(true).into_any_element()
    });
    assert!(close(f(at(vcx, "settings-card-dc").size.height), 60.0));
}

// Controls -------------------------------------------------------------------------------------------------------------

#[gpui::test]
fn toggle_is_36_by_20_knob_travels_16_in_150ms(cx: &mut TestAppContext) {
    assert_eq!(motion::KNOB, Duration::from_millis(150));
    let on = Rc::new(Cell::new(false));
    let state = on.clone();
    let vcx = open(cx, move |_, _| {
        Toggle::new("t", "Sounds", state.get())
            .fit(Fit::Row)
            .into_any_element()
    });
    let track = at(vcx, "toggle-track");
    assert!(close(f(track.size.width), 36.0) && close(f(track.size.height), 20.0));
    let knob = at(vcx, "toggle-knob");
    assert!(close(f(knob.size.width), 16.0));
    assert!(
        close(f(knob.left() - track.left()), 2.0),
        "off: 2 from the edge"
    );

    on.set(true);
    redraw(vcx);
    let mid = at(vcx, "toggle-knob");
    assert!(
        f(mid.left() - track.left()) < 18.0,
        "the knob has not jumped: {mid:?}"
    );
    vcx.executor().advance_clock(Duration::from_millis(200));
    redraw(vcx);
    let end = at(vcx, "toggle-knob");
    assert!(
        close(f(end.left() - track.left()), 18.0),
        "on: 18, 16 further: {end:?}"
    );
}

#[gpui::test]
fn toggle_knob_does_not_animate_under_reduced_motion(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let on = Rc::new(Cell::new(false));
    let state = on.clone();
    let vcx = open(cx, move |_, _| {
        Toggle::new("t", "Sounds", state.get()).into_any_element()
    });
    on.set(true);
    redraw(vcx);
    let (track, knob) = (at(vcx, "toggle-track"), at(vcx, "toggle-knob"));
    assert!(close(f(knob.left() - track.left()), 18.0));
}

#[gpui::test]
fn segmented_settings_is_30_with_26_options(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| {
        div()
            .flex()
            .child(div().debug_selector(|| "seg".to_owned()).flex().child(
                Segmented::new("s", &[("a", "1m"), ("b", "5m"), ("c", "15m")], "b").settings(),
            ))
            .into_any_element()
    });
    let seg = at(vcx, "seg");
    assert!(close(f(seg.size.height), 30.0), "{seg:?}");
    let (a, b) = (at(vcx, "segmented-s-a"), at(vcx, "segmented-s-b-checked"));
    assert!(close(f(a.size.height), 26.0), "{a:?}");
    assert!(close(f(b.left() - a.right()), 2.0), "2 between options");
    // 11 across around the 11.5px label of "1m" (2 chars at 0.6 em).
    assert!(close(f(a.size.width), 22.0 + 2.0 * 11.5 * 0.6), "{a:?}");
}

#[gpui::test]
fn select_settings_is_34_with_12_chevron_10_from_right(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| {
        div()
            .flex()
            .child(
                div().debug_selector(|| "sel".to_owned()).child(
                    Select::new("s", "Server", &[("a", "Alpha"), ("b", "Beta")], "a")
                        .settings(px(170.0)),
                ),
            )
            .into_any_element()
    });
    let sel = at(vcx, "sel");
    assert!(close(f(sel.size.height), 34.0), "{sel:?}");
    assert!(close(f(sel.size.width), 170.0), "{sel:?}");
    let chevron = at(vcx, "select-chevron");
    assert!(close(f(chevron.size.width), 12.0), "{chevron:?}");
    assert!(
        close(f(sel.right() - chevron.right()), 10.0),
        "{sel:?} {chevron:?}"
    );
}

#[gpui::test]
fn row_button_is_30_high(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| {
        div()
            .flex()
            .child(
                div().debug_selector(|| "btn".to_owned()).child(
                    Button::new("b", "Rename")
                        .size(ButtonSize::SettingsRow)
                        .icon(IconName::Pencil),
                ),
            )
            .into_any_element()
    });
    let b = at(vcx, "btn");
    assert!(close(f(b.size.height), 30.0), "{b:?}");
    // 12 + 13 icon + 7 gap + "Rename" at 11.5 + 12.
    assert!(
        close(
            f(b.size.width),
            1.0 + 12.0 + 13.0 + 7.0 + 6.0 * 11.5 * 0.6 + 12.0 + 1.0
        ),
        "{b:?}"
    );
}

#[gpui::test]
fn icon_button_is_30_square_and_named(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| {
        div()
            .flex()
            .child(
                div().debug_selector(|| "ib".to_owned()).child(
                    IconButton::new("i", IconName::Trash2, "Delete role")
                        .size(IconButtonSize::S30)
                        .danger_hover(),
                ),
            )
            .into_any_element()
    });
    let b = at(vcx, "ib");
    assert!(
        close(f(b.size.width), 30.0) && close(f(b.size.height), 30.0),
        "{b:?}"
    );
    let (nodes, _) = tree(vcx);
    assert!(named(&nodes, "Button", "Delete role").is_some());
}

// States ---------------------------------------------------------------------------------------------------------------

#[gpui::test]
fn skeleton_card_announces_its_line_politely(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| {
        Skeleton::new("sk", 3, "Loading devices…").into_any_element()
    });
    redraw(vcx);
    let seq = vcx.update(|window, cx| {
        assert_eq!(
            last_announcement(window, cx).as_deref(),
            Some("Loading devices…")
        );
        announcement_seq(window, cx)
    });
    redraw(vcx);
    assert_eq!(
        vcx.update(|w, cx| announcement_seq(w, cx)),
        seq,
        "said once"
    );
    assert!(close(
        f(at(vcx, "settings-card-sk-card").size.height),
        3.0 * 58.0 + 2.0 + 2.0
    ));
}

#[gpui::test]
fn empty_card_centres_one_sentence(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| {
        EmptyCard::new("e", "No one is banned.").into_any_element()
    });
    let (card, text) = (
        at(vcx, "settings-card-e-card"),
        at(vcx, "settings-empty-text"),
    );
    let (cc, tc) = (
        f(card.left()) + f(card.size.width) / 2.0,
        f(text.left()) + f(text.size.width) / 2.0,
    );
    assert!(close(cc, tc), "{card:?} {text:?}");
}

// Dialog and focus ----------------------------------------------------------------------------------------------------

#[test]
fn confirm_dialog_neutral_tone_uses_accent_free_confirm() {
    use dilla_desktop_ui::components::button::ButtonVariant;
    use dilla_desktop_ui::components::confirm_dialog::confirm_variant;
    assert_eq!(confirm_variant(Tone::Neutral), ButtonVariant::Neutral);
    assert_ne!(confirm_variant(Tone::Neutral), ButtonVariant::Accent);
    assert_ne!(confirm_variant(Tone::Neutral), ButtonVariant::Danger);
    assert_eq!(
        Tone::default(),
        Tone::Neutral,
        "neutral unless a site says otherwise"
    );
}

#[gpui::test]
fn every_settings_control_has_the_focus_ring(cx: &mut TestAppContext) {
    // The ring is the 2px accent, no blur and no offset.
    let ring = focus_ring();
    assert_eq!(ring.len(), 1);
    assert_eq!(f(ring[0].spread_radius), 2.0);
    assert_eq!(f(ring[0].blur_radius), 0.0);
    assert_eq!(ring[0].color, color::ACCENT);
    // Every control is a tab stop, so the ring (a `focus_visible` style on each) can show: the toggle, a segmented
    // option, the select, a button and an icon button are reached in turn.
    let vcx = open(cx, |_, _| {
        div()
            .flex()
            .gap(px(8.0))
            .child(Toggle::new("t", "Sounds", false).on_change(|_, _, _| {}))
            .child(Segmented::new("s", &[("a", "A"), ("b", "B")], "a").settings())
            .child(Select::new("sel", "Server", &[("a", "Alpha")], "a").settings(px(120.0)))
            .child(Button::new("b", "Rename").size(ButtonSize::SettingsRow))
            .child(IconButton::new("i", IconName::Trash2, "Delete").size(IconButtonSize::S30))
            .into_any_element()
    });
    let mut stops = 0;
    let mut seen = std::collections::HashSet::new();
    for _ in 0..5 {
        vcx.update(|window, cx| window.focus_next(cx));
        redraw(vcx);
        let (_, focus) = tree(vcx);
        if seen.insert(focus) {
            stops += 1;
        }
    }
    assert_eq!(stops, 5, "five controls, five tab stops");
}

// Fix round 1 ----------------------------------------------------------------------------------------------------------

#[gpui::test]
fn a_long_hint_stays_20_left_of_a_wide_control(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| {
        SettingsRow::new("r", "Name")
            .hint(
                "A long hint that runs on and on so that it must wrap well before the control. "
                    .repeat(4),
            )
            .child(block("c", 220.0, 34.0))
            .menu(
                "Name",
                vec![MenuItem::new("a", "A")],
                Some("Actions for Name"),
                |_, _, _| {},
            )
            .into_any_element()
    });
    let (hint, c) = (at(vcx, "settings-row-r-hint"), at(vcx, "c"));
    assert!(
        f(hint.right()) <= f(c.left()) - 20.0 + 0.5,
        "{hint:?} {c:?}"
    );
    assert!(f(hint.size.width) <= 460.0);
    let text = at(vcx, "settings-row-r-text");
    assert!(
        f(text.bottom()) >= f(hint.bottom()),
        "the column holds its hint: {text:?} {hint:?}"
    );
}

#[gpui::test]
fn stacked_row_shows_its_failure_and_try_again(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| {
        SettingsRow::new("r", "Description")
            .layout(Layout::Stacked)
            .status(RowStatus::Failed {
                message: "Couldn’t save that.".into(),
                retry_label: "Try again".into(),
                on_retry: Rc::new(|_, _| {}),
            })
            .child(block("field", 200.0, 38.0))
            .into_any_element()
    });
    let (nodes, _) = tree(vcx);
    assert!(named(&nodes, "Button", "Try again").is_some());
    assert!(
        vcx.debug_bounds("settings-row-r-hint").is_some(),
        "the failure text is drawn"
    );
    let (row, field) = (at(vcx, "settings-row-r"), at(vcx, "field"));
    assert!(f(field.bottom()) <= f(row.bottom()));
}

#[gpui::test]
fn stacked_row_shows_and_says_saved(cx: &mut TestAppContext) {
    let since = Instant::now();
    let vcx = open(cx, move |_, _| {
        SettingsRow::new("r", "Description")
            .layout(Layout::Stacked)
            .status(RowStatus::Saved {
                since,
                label: "Saved".into(),
            })
            .child(block("field", 200.0, 38.0))
            .into_any_element()
    });
    assert!(vcx.debug_bounds("settings-saved-r-saved").is_some());
    vcx.update(|window, cx| {
        assert_eq!(last_announcement(window, cx).as_deref(), Some("Saved"));
    });
}

#[gpui::test]
fn action_only_row_shows_its_failure(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| {
        SettingsRow::new("r", "Sign out")
            .layout(Layout::ActionOnly)
            .status(RowStatus::Failed {
                message: "Couldn’t sign out.".into(),
                retry_label: "Try again".into(),
                on_retry: Rc::new(|_, _| {}),
            })
            .child(block("b", 100.0, 30.0))
            .into_any_element()
    });
    assert!(
        vcx.debug_bounds("settings-row-r-hint").is_some(),
        "the failure text is drawn"
    );
}

/// An action-only row's hint (Post role panel's progress or what it found missing) is drawn beside its button too.
#[gpui::test]
fn action_only_row_shows_its_hint(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| {
        SettingsRow::new("r", "Post")
            .layout(Layout::ActionOnly)
            .hint("Publishing")
            .child(block("b", 100.0, 30.0))
            .into_any_element()
    });
    let (b, hint) = (at(vcx, "b"), at(vcx, "settings-row-r-hint"));
    assert!(hint.left() > b.right(), "beside the button");
}

/// Task 6 (README §8): a row search opened draws the 2px accent ring around itself, inside its own box (out of the flow:
/// the row keeps its size), and none without it. The host keeps it on for 1.2 s.
#[gpui::test]
fn ring_draws_a_ring_over_the_row_box_without_moving_it(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| {
        SettingsRow::new("ringed", "Reduced motion")
            .ring(true)
            .into_any_element()
    });
    let row = at(vcx, "settings-row-ringed");
    let ring = at(vcx, "settings-row-ringed-ring");
    assert_eq!(ring, row, "the ring covers the row's box");
    assert!(close(f(row.size.height), 58.0), "the row keeps its height");
    let plain = open(cx, |_, _| {
        SettingsRow::new("plain", "Reduced motion").into_any_element()
    });
    assert!(plain.debug_bounds("settings-row-plain-ring").is_none());
    assert_eq!(
        dilla_desktop_ui::components::settings::row::RING_WIDTH,
        2.0,
        "METRICS.md: the focus ring is 2px"
    );
}

// Tag tone (settings redesign Task 12) ----------------------------------------------------------------------------------

/// The description of the node labelled `label`, if it has one.
fn description_of(vcx: &mut VisualTestContext, label: &str) -> Option<String> {
    let _ = tree(vcx);
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let update = window.a11y_tree_update().expect("a frame with a11y on");
        update
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some(label))
            .and_then(|(_, n)| n.description().map(str::to_owned))
    })
}

/// A row's tag is Accent unless the row says otherwise; each tone is drawn, on the label line.
#[gpui::test]
fn tag_defaults_to_accent_and_takes_a_tone(cx: &mut TestAppContext) {
    use dilla_desktop_ui::components::tag::TagTone;
    let vcx = open(cx, |_, _| {
        div()
            .flex()
            .flex_col()
            .child(SettingsRow::new("a", "Bot").tag("Beta"))
            .child(
                SettingsRow::new("d", "Lin")
                    .tag("Safety number changed")
                    .tag_tone(TagTone::Danger),
            )
            .child(
                SettingsRow::new("o", "Björn")
                    .tag("Verified")
                    .tag_tone(TagTone::Ok),
            )
            .child(
                SettingsRow::new("n", "Mira")
                    .tag("Not compared yet")
                    .tag_tone(TagTone::Neutral),
            )
            .child(
                SettingsRow::new("w", "Ola")
                    .tag("Unlisted")
                    .tag_tone(TagTone::Warn),
            )
            .into_any_element()
    });
    assert!(
        vcx.debug_bounds("settings-row-a-tag-accent").is_some(),
        "Accent by default"
    );
    assert!(vcx.debug_bounds("settings-row-d-tag-danger").is_some());
    assert!(vcx.debug_bounds("settings-row-o-tag-ok").is_some());
    assert!(vcx.debug_bounds("settings-row-n-tag-neutral").is_some());
    assert!(vcx.debug_bounds("settings-row-w-tag-warn").is_some());
    // The tag sits on the label line, right of the label's start.
    let tag = at(vcx, "settings-row-d-tag");
    let text = at(vcx, "settings-row-d-text");
    assert!(tag.top() >= text.top() && tag.bottom() <= text.bottom());
    assert!(tag.left() > text.left());
}

/// The tag is said: it leads the row's description, before the hint.
#[gpui::test]
fn the_description_includes_the_tag(cx: &mut TestAppContext) {
    use dilla_desktop_ui::components::tag::TagTone;
    let vcx = open(cx, |_, _| {
        div()
            .flex()
            .flex_col()
            .child(
                SettingsRow::new("d", "Lin")
                    .tag("Safety number changed")
                    .tag_tone(TagTone::Danger),
            )
            .child(
                SettingsRow::new("h", "Mira")
                    .tag("Not compared yet")
                    .tag_tone(TagTone::Neutral)
                    .hint("Open a conversation first."),
            )
            .child(SettingsRow::new("p", "Plain").hint("Only a hint"))
            .into_any_element()
    });
    assert_eq!(
        description_of(vcx, "Lin").as_deref(),
        Some("Safety number changed")
    );
    assert_eq!(
        description_of(vcx, "Mira").as_deref(),
        Some("Not compared yet. Open a conversation first.")
    );
    assert_eq!(description_of(vcx, "Plain").as_deref(), Some("Only a hint"));
}

/// A button's accessible name may say more than its visible label (a row's "Compare" is "Compare safety numbers with
/// Lin"); without one, the label is the name.
#[gpui::test]
fn button_a11y_name_replaces_the_label(cx: &mut TestAppContext) {
    let vcx = open(cx, |_, _| {
        div()
            .flex()
            .child(
                Button::new("compare", "Compare")
                    .size(ButtonSize::SettingsRow)
                    .a11y_name("Compare safety numbers with Lin"),
            )
            .child(Button::new("plain", "Unblock").size(ButtonSize::SettingsRow))
            .into_any_element()
    });
    let (nodes, _) = tree(vcx);
    assert!(named(&nodes, "Button", "Compare safety numbers with Lin").is_some());
    assert!(named(&nodes, "Button", "Compare").is_none());
    assert!(named(&nodes, "Button", "Unblock").is_some());
}
