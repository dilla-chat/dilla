//! Package 11.1: the shared components' screen-reader semantics, in a test window with accessibility switched on (the
//! vendored GPUI's `Window::activate_a11y_for_test`): each component's AccessKit node has the role, name and state a
//! reader announces, dialogs are modal, the announcer reads each announcement once (a new node every time), and the
//! focused control is the tree's focus. The screens are `tests/a11y.rs` (the automation build, per fixture).

use dilla_desktop_ui::IconName;
use dilla_desktop_ui::a11y::{Live, READ_ONCE_MS, announce, announce_once};
use dilla_desktop_ui::components::dialog::Dialog;
use dilla_desktop_ui::components::icon_button::IconButton;
use dilla_desktop_ui::components::row::{Row, RowKind};
use dilla_desktop_ui::components::toggle::Toggle;
use dilla_desktop_ui::components::{Button, ButtonVariant};
use dilla_parity::a11y::{Node, Tree};
use gpui::accesskit::{Action, TreeUpdate};
use gpui::{
    ClipboardItem, Context, Entity, FocusHandle, InteractiveElement, IntoElement, Keystroke,
    Modifiers, ParentElement, Render, Styled, TestAppContext, VisualTestContext, Window, div,
};

/// The tree the window's last frame built, as the lint reads it.
fn tree_of(update: &TreeUpdate, scale: f32) -> Tree {
    let scale = f64::from(scale);
    Tree {
        root: update.tree.as_ref().map(|t| t.root.0),
        focus: update.focus.0,
        nodes: update
            .nodes
            .iter()
            .map(|(id, n)| Node {
                id: id.0,
                role: format!("{:?}", n.role()),
                label: n.label().map(str::to_owned),
                value: n.value().map(str::to_owned),
                description: n.description().map(str::to_owned),
                placeholder: n.placeholder().map(str::to_owned),
                children: n.children().iter().map(|c| c.0).collect(),
                bounds: n.bounds().map(|r| {
                    [
                        r.x0 / scale,
                        r.y0 / scale,
                        (r.x1 - r.x0) / scale,
                        (r.y1 - r.y0) / scale,
                    ]
                }),
                click: n.supports_action(Action::Click),
                focus: n.supports_action(Action::Focus),
                modal: n.is_modal(),
                live: match n.live() {
                    Some(Live::Polite) => Some("polite".to_owned()),
                    Some(Live::Assertive) => Some("assertive".to_owned()),
                    _ => None,
                },
                toggled: n.toggled().map(|t| format!("{t:?}")),
                selected: n.is_selected(),
                expanded: n.is_expanded(),
                disabled: n.is_disabled(),
            })
            .collect(),
    }
}

/// Switches accessibility on, draws a frame and reads its tree.
fn draw(cx: &mut VisualTestContext) -> Tree {
    cx.update(|window, cx| {
        window.activate_a11y_for_test();
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        tree_of(
            &window
                .a11y_tree_update()
                .expect("a frame with accessibility on"),
            scale,
        )
    })
}

struct Host {
    save: FocusHandle,
    dialog: bool,
}

impl Render for Host {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("host")
            .size_full()
            .flex()
            .gap_4()
            .child(
                Button::new("save", "Save")
                    .variant(ButtonVariant::Accent)
                    .focus_handle(&self.save)
                    .on_click(|_, _, _| {}),
            )
            .child(Button::new("off", "Archive").disabled(true))
            .child(
                Row::new("locked-row", "vault", RowKind::Text)
                    .private_named("private")
                    .on_click(|_, _, _| {}),
            )
            .child(Row::new("open-chan", "lobby", RowKind::Text).on_click(|_, _, _| {}))
            .child(Button::new("open-row", "Everyone").expanded(true))
            .child(Button::new("shut-row", "Operators").expanded(false))
            .child(
                IconButton::new("mute", IconName::MicOff, "Mute")
                    .pressed(true)
                    .on_click(|_, _, _| {}),
            )
            .child(Toggle::new("sounds", "Call sounds", false).on_change(|_, _, _| {}))
            .child(
                Dialog::new("rename", "Rename channel", "Close")
                    .open(self.dialog)
                    .body(div().child("body")),
            )
    }
}

fn install(cx: &mut TestAppContext) {
    cx.update(dilla_desktop::install);
}

#[gpui::test]
fn components_have_their_roles_names_and_states(cx: &mut TestAppContext) {
    install(cx);
    let (_, cx) = cx.add_window_view(|_, cx| Host {
        save: cx.focus_handle().tab_stop(true),
        dialog: false,
    });
    let tree = draw(cx);
    let save = tree.find("Button", "Save").expect("the Save button");
    assert!(save.click && save.focus, "Save is clickable and focusable");
    let archive = tree.find("Button", "Archive").expect("the disabled button");
    assert!(archive.disabled, "a disabled button says so");
    let open = tree
        .find("Button", "Everyone")
        .expect("the open disclosure");
    assert_eq!(
        tree.nodes
            .iter()
            .filter(|n| n.role == "Image" && n.label.as_deref() == Some("private"))
            .count(),
        1,
        "the locked row has one lock named private and the open row none"
    );
    let shut = tree.find("Button", "Operators").expect("the closed one");
    assert_eq!(open.expanded, Some(true), "a disclosure says it is open");
    assert_eq!(shut.expanded, Some(false), "and when it is closed");
    assert!(open.toggled.is_none(), "a disclosure is not a toggle");
    let mute = tree
        .find("Button", "Mute")
        .expect("the icon button, named by its label");
    assert_eq!(
        mute.toggled.as_deref(),
        Some("True"),
        "a pressed toggle is on"
    );
    let sounds = tree
        .find("Switch", "Call sounds")
        .expect("the toggle is a switch named by its label");
    assert_eq!(sounds.toggled.as_deref(), Some("False"));
    assert!(
        tree.by_role("Dialog").next().is_none(),
        "a closed dialog has no node"
    );
    assert_eq!(tree.lint(), Vec::new(), "the components pass the tree lint");
}

#[gpui::test]
fn an_open_dialog_is_modal_and_named_by_its_title(cx: &mut TestAppContext) {
    install(cx);
    let (_, cx) = cx.add_window_view(|_, cx| Host {
        save: cx.focus_handle().tab_stop(true),
        dialog: true,
    });
    let tree = draw(cx);
    let dialog = tree
        .find("Dialog", "Rename channel")
        .expect("the dialog, named by its title");
    assert!(dialog.modal, "the dialog is modal (aria-modal)");
    let close = tree.find("Button", "Close").expect("its close button");
    assert!(
        tree.inside(close.id, "Dialog", Some("Rename channel")),
        "the close button is inside the dialog"
    );
    assert_eq!(tree.lint(), Vec::new());
}

#[gpui::test]
fn the_focused_control_is_the_trees_focus(cx: &mut TestAppContext) {
    install(cx);
    let (host, cx) = cx.add_window_view(|_, cx| Host {
        save: cx.focus_handle().tab_stop(true),
        dialog: false,
    });
    let save = host.read_with(cx, |h, _| h.save.clone());
    cx.update(|window, cx| save.focus(window, cx));
    let tree = draw(cx);
    let focused = tree.focused().expect("a node holds the focus");
    assert_eq!(
        (focused.role.as_str(), focused.name()),
        ("Button", Some("Save"))
    );
}

struct Announcing;

impl Render for Announcing {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("root")
            .size_full()
            .child(dilla_desktop_ui::a11y::announcer(window, cx))
    }
}

#[gpui::test]
fn each_announcement_is_a_new_polite_live_node(cx: &mut TestAppContext) {
    install(cx);
    let (_, cx) = cx.add_window_view(|_, _| Announcing);
    let quiet = draw(cx);
    assert!(
        quiet.by_role("Status").next().is_none(),
        "nothing announced yet"
    );
    cx.update(|window, cx| announce("Copied", window, cx));
    let first = draw(cx);
    let a = first
        .find("Status", "Copied")
        .expect("the announcement")
        .clone();
    assert_eq!(a.live.as_deref(), Some("polite"));
    assert_eq!(a.value.as_deref(), Some("Copied"), "macOS reads the value");
    cx.update(|window, cx| announce("Copied", window, cx));
    let second = draw(cx);
    let b = second
        .find("Status", "Copied")
        .expect("the repeated announcement");
    assert_ne!(
        a.id, b.id,
        "a repeat is a new node, so the reader says it again"
    );
}

/// A line read once stays for its whole time however many frames are drawn meanwhile (a call's video, an effect), so a
/// reader that asks for the node after it was told of it still finds it; then it is gone, with no frame asked for here.
#[gpui::test]
fn a_line_read_once_stays_for_its_time_and_not_for_a_count_of_frames(cx: &mut TestAppContext) {
    use std::time::Duration;
    install(cx);
    let (_, cx) = cx.add_window_view(|_, _| Announcing);
    draw(cx);
    cx.update(|window, cx| announce_once("Read me", window, cx));
    for frame in 0..10 {
        cx.executor().advance_clock(Duration::from_millis(10));
        assert!(
            draw(cx).find("Status", "Read me").is_some(),
            "frame {frame}"
        );
    }
    let last = |cx: &mut VisualTestContext| {
        let update = cx.update(|window, _| window.a11y_tree_update());
        tree_of(&update.expect("accessibility is on"), 1.0)
    };
    cx.executor()
        .advance_clock(Duration::from_millis(READ_ONCE_MS - 110));
    cx.run_until_parked();
    assert!(last(cx).find("Status", "Read me").is_some(), "not yet");
    cx.executor().advance_clock(Duration::from_millis(20));
    cx.run_until_parked();
    assert!(last(cx).find("Status", "Read me").is_none(), "gone");
}

// ---- Banner ----

use dilla_desktop_ui::components::banner::{Banner, BannerTone};

struct Banners;

impl Render for Banners {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("root")
            .size_full()
            .child(Banner::new("info", BannerTone::Info, "Sync is off."))
            .child(
                Banner::new("warn", BannerTone::Warn, "This server is slow.")
                    .action("Retry", |_, _, _| {}),
            )
            .child(Banner::new("danger", BannerTone::Danger, "That did not work.").wrapped())
    }
}

/// A banner's text is a paragraph a reader's cursor reaches and reads again, in every tone; its action is a node beside
/// it. Nothing of it is live: a caller that wants it said reads it out itself (`a11y::announce_once`).
#[gpui::test]
fn a_banners_text_is_a_paragraph_and_never_live(cx: &mut TestAppContext) {
    install(cx);
    let (_, cx) = cx.add_window_view(|_, _| Banners);
    let tree = draw(cx);
    let texts: Vec<_> = tree
        .by_role("Paragraph")
        .map(|n| (n.label.as_deref(), n.children.len()))
        .collect();
    let text = |t| (Some(t), 0);
    assert_eq!(
        texts,
        [
            text("Sync is off."),
            text("This server is slow."),
            text("That did not work."),
        ]
    );
    assert!(tree.find("Button", "Retry").is_some());
    assert!(tree.by_role("Alert").next().is_none());
    assert!(tree.nodes.iter().all(|n| n.live.is_none()));
}

// ---- AccessPicker (Task 7) ----

use dilla_desktop_ui::components::access_picker::{AccessPicker, PickerChip, PickerOption};
use dilla_desktop_ui::components::tooltip::SHOW_DELAY;

fn chip(key: &str, name: &str, removable: bool, hover: &[&str]) -> PickerChip {
    PickerChip {
        key: key.to_owned().into(),
        label: key.to_owned().into(),
        detail: "2 members".into(),
        name: name.to_owned().into(),
        removable,
        hover: hover.iter().map(|h| (*h).to_owned().into()).collect(),
    }
}

fn option(key: &str, person: bool) -> PickerOption {
    PickerOption {
        key: key.to_owned().into(),
        label: key.to_owned().into(),
        person,
    }
}

struct PickerHost {
    root: FocusHandle,
    removed: Vec<String>,
    added: Vec<(String, bool)>,
}

impl Render for PickerHost {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (remove, add) = (cx.entity(), cx.entity());
        div()
            .id("picker-host")
            .track_focus(&self.root)
            .on_action(|_: &dilla_desktop::screens::FocusNext, window, cx| window.focus_next(cx))
            .size_full()
            .child(
                AccessPicker::new(
                    "picker",
                    "Who can access #lobby".into(),
                    chip("fixed", "Owner and admins, always", false, &["Ada", "Bo"]),
                )
                .access(vec![
                    chip("mods", "mods, 2 members, remove", true, &["Cy", "Di"]),
                    chip("crew", "crew, 3 members, remove", true, &[]),
                ])
                .except(Some(vec![chip("eve", "eve, 1 member, remove", true, &[])]))
                .options(
                    vec![
                        option("ana", true),
                        option("staff", false),
                        option("bo", true),
                        option("admins", false),
                    ],
                    "Add".into(),
                    "Except".into(),
                )
                .except_add("Hide from".into(), "Add exception".into())
                .on_remove(move |key, _, cx| {
                    remove.update(cx, |h, _| h.removed.push(key.to_string()));
                })
                .on_add(move |key, except, _, cx| {
                    add.update(cx, |h, _| h.added.push((key.to_string(), except)));
                }),
            )
    }
}

fn picker_host(cx: &mut TestAppContext) -> (Entity<PickerHost>, &mut VisualTestContext) {
    install(cx);
    let (host, cx) = cx.add_window_view(|_, cx| PickerHost {
        root: cx.focus_handle(),
        removed: Vec::new(),
        added: Vec::new(),
    });
    let root = host.read_with(cx, |h, _| h.root.clone());
    cx.update(|window, cx| root.focus(window, cx));
    (host, cx)
}

#[gpui::test]
fn access_picker_chips_are_a_list_of_named_buttons(cx: &mut TestAppContext) {
    let (_host, cx) = picker_host(cx);
    let tree = draw(cx);
    assert!(
        tree.find("List", "Who can access #lobby").is_some(),
        "the chips are a list named by the title"
    );
    for name in [
        "Owner and admins, always",
        "mods, 2 members, remove",
        "crew, 3 members, remove",
        "eve, 1 member, remove",
    ] {
        let chip = tree.find("Button", name).expect(name);
        assert!(chip.focus, "{name} is reachable");
        assert_eq!(
            chip.click,
            name.ends_with("remove"),
            "{name}: only a removable chip can be activated (to remove it)"
        );
        assert_eq!(chip.description.as_deref(), Some("2 members"), "{name}");
        assert!(
            tree.inside(chip.id, "List", Some("Who can access #lobby")),
            "{name} is in the list"
        );
    }
    let adds: Vec<_> = tree.by_role("ComboBox").collect();
    assert_eq!(adds.len(), 2, "one Add per row");
    assert!(tree.find("ComboBox", "Add").is_some());
    assert!(tree.find("ComboBox", "Hide from").is_some());
    assert!(adds.iter().all(|a| a.expanded == Some(false) && a.focus));
    assert_eq!(tree.lint(), Vec::new());
}

/// WCAG 2.4.6: the grant Add and the Except row's Add read differently on screen (the dim text in each field, which is
/// its placeholder), and each one's name starts with what it shows (2.5.3).
#[gpui::test]
fn the_two_adds_have_different_visible_labels(cx: &mut TestAppContext) {
    let (_host, cx) = picker_host(cx);
    let tree = draw(cx);
    let adds: Vec<_> = tree.by_role("ComboBox").collect();
    let shown: Vec<_> = adds.iter().map(|a| a.placeholder.as_deref()).collect();
    assert_eq!(shown, [Some("Add"), Some("Hide from")]);
    for add in &adds {
        let (name, label) = (
            add.name().unwrap_or_default(),
            add.placeholder.as_deref().unwrap_or_default(),
        );
        assert!(name.starts_with(label), "{name:?} starts with {label:?}");
    }
    assert_ne!(adds[0].name(), adds[1].name());
}

#[gpui::test]
fn backspace_on_a_chip_removes_it(cx: &mut TestAppContext) {
    let (host, cx) = picker_host(cx);
    cx.simulate_keystrokes("tab tab");
    let tree = draw(cx);
    assert_eq!(
        tree.focused().and_then(Node::name),
        Some("mods, 2 members, remove")
    );
    cx.simulate_keystrokes("backspace");
    cx.simulate_keystrokes("tab delete");
    assert_eq!(
        host.read_with(cx, |h, _| h.removed.clone()),
        ["mods", "crew"],
        "Backspace and Delete both remove"
    );
}

#[gpui::test]
fn delete_on_the_fixed_chip_does_nothing(cx: &mut TestAppContext) {
    let (host, cx) = picker_host(cx);
    cx.simulate_keystrokes("tab");
    let tree = draw(cx);
    assert_eq!(
        tree.focused().and_then(Node::name),
        Some("Owner and admins, always")
    );
    cx.simulate_keystrokes("delete backspace");
    assert!(host.read_with(cx, |h, _| h.removed.is_empty()));
}

#[gpui::test]
fn enter_on_add_opens_the_search_and_escape_returns_focus(cx: &mut TestAppContext) {
    let (host, cx) = picker_host(cx);
    // fixed, mods, crew, then the access row's Add.
    cx.simulate_keystrokes("tab tab tab tab");
    let tree = draw(cx);
    let add = tree.focused().expect("a focus");
    assert_eq!((add.role.as_str(), add.name()), ("ComboBox", Some("Add")));
    assert_eq!(add.expanded, Some(false));
    cx.simulate_keystrokes("enter");
    let tree = draw(cx);
    assert_eq!(tree.find("ComboBox", "Add").unwrap().expanded, Some(true));
    assert!(tree.find("ListBox", "Add").is_some(), "the options open");
    cx.simulate_keystrokes("escape");
    let tree = draw(cx);
    assert!(tree.find("ListBox", "Add").is_none(), "Escape closes it");
    let focus = tree.focused().expect("a focus");
    assert_eq!(
        (focus.role.as_str(), focus.name()),
        ("ComboBox", Some("Add")),
        "and the focus is back on Add"
    );
    // Picking: open, down, Enter (roles come first: staff, then admins).
    cx.simulate_keystrokes("enter down enter");
    assert_eq!(
        host.read_with(cx, |h, _| h.added.clone()),
        [("admins".to_owned(), false)]
    );
}

#[gpui::test]
fn the_add_search_lists_roles_before_people(cx: &mut TestAppContext) {
    let (host, cx) = picker_host(cx);
    cx.simulate_keystrokes("tab tab tab tab enter");
    let tree = draw(cx);
    let list = tree.find("ListBox", "Add").expect("the open list");
    let names: Vec<_> = list
        .children
        .iter()
        .filter_map(|id| tree.node(*id).and_then(Node::name))
        .collect();
    assert_eq!(names, ["staff", "admins", "ana", "bo"]);
    // Typing filters by substring.
    cx.simulate_keystrokes("a d");
    let tree = draw(cx);
    let names: Vec<_> = tree
        .by_role("ListBoxOption")
        .filter_map(Node::name)
        .collect();
    assert_eq!(names, ["admins"]);
    // The Except row's own Add says except.
    cx.simulate_keystrokes("escape tab tab enter enter");
    assert_eq!(
        host.read_with(cx, |h, _| h.added.clone()),
        [("staff".to_owned(), true)]
    );
}

#[gpui::test]
fn focusing_a_chip_shows_its_member_list(cx: &mut TestAppContext) {
    let (_host, cx) = picker_host(cx);
    cx.simulate_keystrokes("tab tab");
    draw(cx);
    assert!(
        cx.debug_bounds("access-tip-mods").is_none(),
        "not before the show delay"
    );
    cx.executor().advance_clock(SHOW_DELAY);
    draw(cx);
    assert!(
        cx.debug_bounds("access-tip-mods").is_some(),
        "the focused chip lists its members"
    );
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(cx.debug_bounds("access-tip-mods").is_none(), "Escape hides");
    // A chip with no members to list shows none.
    cx.simulate_keystrokes("tab");
    cx.executor().advance_clock(SHOW_DELAY);
    draw(cx);
    assert!(cx.debug_bounds("access-tip-crew").is_none());
}

/// An AFK channel: the fixed `Everyone, always` chip and nothing to add.
struct AfkHost {
    root: FocusHandle,
}

impl Render for AfkHost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("afk-host")
            .track_focus(&self.root)
            .on_action(|_: &dilla_desktop::screens::FocusNext, window, cx| window.focus_next(cx))
            .size_full()
            .child(
                AccessPicker::new(
                    "afk",
                    "Who can access #afk".into(),
                    chip("fixed", "Everyone, always", false, &[]),
                )
                .options(
                    vec![option("staff", false)],
                    "Add".into(),
                    "Except".into(),
                ),
            )
    }
}

#[gpui::test]
fn an_afk_row_has_no_add(cx: &mut TestAppContext) {
    install(cx);
    let (host, cx) = cx.add_window_view(|_, cx| AfkHost {
        root: cx.focus_handle(),
    });
    let root = host.read_with(cx, |h, _| h.root.clone());
    cx.update(|window, cx| root.focus(window, cx));
    let tree = draw(cx);
    assert!(tree.find("Button", "Everyone, always").is_some());
    assert!(tree.by_role("ComboBox").next().is_none(), "no Add");
    cx.simulate_keystrokes("tab tab");
    let tree = draw(cx);
    assert_eq!(
        tree.focused().and_then(Node::name),
        Some("Everyone, always"),
        "the fixed chip is the only tab stop"
    );
    assert_eq!(tree.lint(), Vec::new());
}

/// A picker whose removals take effect, as the screen's do: the removed chip is gone in the next frame.
struct LiveHost {
    root: FocusHandle,
    access: Vec<&'static str>,
    except: Vec<&'static str>,
}

impl Render for LiveHost {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let remove = cx.entity();
        let chips = |keys: &[&str]| -> Vec<PickerChip> {
            keys.iter()
                .map(|k| chip(k, &format!("{k}, remove"), true, &[]))
                .collect()
        };
        div()
            .id("live-host")
            .track_focus(&self.root)
            .on_action(|_: &dilla_desktop::screens::FocusNext, window, cx| window.focus_next(cx))
            .size_full()
            .child(
                AccessPicker::new(
                    "live",
                    "Who can access #lobby".into(),
                    chip("fixed", "Owner and admins, always", false, &[]),
                )
                .access(chips(&self.access))
                .except(Some(chips(&self.except)))
                .options(
                    vec![option("staff", false), option("ana", true)],
                    "Add".into(),
                    "Except".into(),
                )
                .except_add("Hide from".into(), "Add exception".into())
                .on_add(|_, _, _, _| {})
                .on_remove(move |key, _, cx| {
                    let key = key.to_string();
                    remove.update(cx, |h, cx| {
                        h.access.retain(|k| *k != key);
                        h.except.retain(|k| *k != key);
                        cx.notify();
                    });
                }),
            )
    }
}

fn live_host<'a>(
    cx: &'a mut TestAppContext,
    access: &[&'static str],
    except: &[&'static str],
) -> &'a mut VisualTestContext {
    install(cx);
    let (access, except) = (access.to_vec(), except.to_vec());
    let (host, cx) = cx.add_window_view(move |_, cx| LiveHost {
        root: cx.focus_handle(),
        access,
        except,
    });
    let root = host.read_with(cx, |h, _| h.root.clone());
    cx.update(|window, cx| root.focus(window, cx));
    cx
}

/// The focused control's role and name.
fn focus_of(tree: &Tree) -> (String, Option<String>) {
    let focus = tree.focused().expect("a focus");
    (focus.role.clone(), focus.name().map(str::to_owned))
}

/// WCAG 2.4.3: a removed chip hands the focus to the chip that takes its place in the same row.
#[gpui::test]
fn removing_a_chip_focuses_the_one_that_takes_its_place(cx: &mut TestAppContext) {
    let cx = live_host(cx, &["mods", "crew"], &["eve"]);
    cx.simulate_keystrokes("tab tab");
    assert_eq!(focus_of(&draw(cx)).1.as_deref(), Some("mods, remove"));
    cx.simulate_keystrokes("delete");
    assert_eq!(
        focus_of(&draw(cx)),
        ("Button".to_owned(), Some("crew, remove".to_owned()))
    );
}

/// WCAG 2.4.3: the last chip of the access row hands the focus to that row's Add, not to the first exception in the row
/// below.
#[gpui::test]
fn removing_the_last_access_chip_focuses_the_rows_add(cx: &mut TestAppContext) {
    let cx = live_host(cx, &["mods", "crew"], &["eve"]);
    cx.simulate_keystrokes("tab tab tab");
    assert_eq!(focus_of(&draw(cx)).1.as_deref(), Some("crew, remove"));
    cx.simulate_keystrokes("backspace");
    assert_eq!(
        focus_of(&draw(cx)),
        ("ComboBox".to_owned(), Some("Add".to_owned()))
    );
}

/// WCAG 2.4.3: the last exception of a row shown only for its chips closes the row, and the focus goes to the "Add
/// exception" button that takes its place.
#[gpui::test]
fn removing_the_last_exception_focuses_add_exception(cx: &mut TestAppContext) {
    let cx = live_host(cx, &["mods"], &["eve"]);
    // fixed, mods, the access row's Add, eve.
    cx.simulate_keystrokes("tab tab tab tab");
    assert_eq!(focus_of(&draw(cx)).1.as_deref(), Some("eve, remove"));
    cx.simulate_keystrokes("delete");
    let tree = draw(cx);
    assert!(
        tree.find("ComboBox", "Hide from").is_none(),
        "the Except row closed"
    );
    assert_eq!(
        focus_of(&tree),
        ("Button".to_owned(), Some("Add exception".to_owned()))
    );
}

/// WCAG 2.4.3: the last of several exceptions hands the focus to the Except row's own Add.
#[gpui::test]
fn removing_the_last_of_several_exceptions_focuses_the_except_add(cx: &mut TestAppContext) {
    let cx = live_host(cx, &["mods"], &["eve", "kim"]);
    cx.simulate_keystrokes("tab tab tab tab tab");
    assert_eq!(focus_of(&draw(cx)).1.as_deref(), Some("kim, remove"));
    cx.simulate_keystrokes("delete");
    assert_eq!(
        focus_of(&draw(cx)),
        ("ComboBox".to_owned(), Some("Hide from".to_owned()))
    );
}

/// Opens the Add search the way a keyboard user does.
fn open_add(cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("tab tab tab tab enter");
}

/// One keystroke straight to the window, with the `key_char` the platform would have given it.
fn dispatch(cx: &mut VisualTestContext, keystroke: Keystroke) {
    cx.update(|window, cx| window.dispatch_keystroke(keystroke, cx));
}

fn add_value(cx: &mut VisualTestContext) -> Option<String> {
    draw(cx).find("ComboBox", "Add").unwrap().value.clone()
}

#[gpui::test]
fn typing_goes_through_the_input_handler(cx: &mut TestAppContext) {
    let (_host, cx) = picker_host(cx);
    open_add(cx);
    cx.simulate_input("an");
    let tree = draw(cx);
    assert_eq!(
        tree.find("ComboBox", "Add").unwrap().value.as_deref(),
        Some("an")
    );
    assert!(tree.find("ListBoxOption", "ana").is_some());
    for key in ["staff", "bo", "admins"] {
        assert!(tree.find("ListBoxOption", key).is_none(), "{key}");
    }
}

#[gpui::test]
fn a_long_paste_is_capped_and_the_field_still_draws(cx: &mut TestAppContext) {
    let (_host, cx) = picker_host(cx);
    open_add(cx);
    cx.write_to_clipboard(ClipboardItem::new_string("x".repeat(10_000)));
    cx.simulate_keystrokes("secondary-v");
    assert_eq!(add_value(cx).unwrap().chars().count(), 100);
}

#[gpui::test]
fn altgr_v_types_its_character_and_does_not_paste(cx: &mut TestAppContext) {
    let (_host, cx) = picker_host(cx);
    open_add(cx);
    cx.write_to_clipboard(ClipboardItem::new_string("pasted".into()));
    dispatch(
        cx,
        Keystroke {
            modifiers: Modifiers {
                control: true,
                alt: true,
                ..Default::default()
            },
            key: "v".into(),
            key_char: Some("@".into()),
        },
    );
    assert_eq!(add_value(cx).as_deref(), Some("@"));
}

#[gpui::test]
fn a_closed_field_takes_no_typed_text(cx: &mut TestAppContext) {
    let (_host, cx) = picker_host(cx);
    cx.simulate_keystrokes("tab tab tab tab");
    cx.simulate_input("a");
    let tree = draw(cx);
    let add = tree.find("ComboBox", "Add").unwrap();
    assert_eq!(add.expanded, Some(false));
    assert_eq!(add.value.as_deref().unwrap_or(""), "");
}

#[gpui::test]
fn altgr_types_into_the_search(cx: &mut TestAppContext) {
    let (_host, cx) = picker_host(cx);
    open_add(cx);
    dispatch(
        cx,
        Keystroke {
            modifiers: Modifiers {
                control: true,
                alt: true,
                ..Default::default()
            },
            key: "q".into(),
            key_char: Some("@".into()),
        },
    );
    assert_eq!(add_value(cx).as_deref(), Some("@"));
}

#[gpui::test]
fn an_ime_commit_types_into_the_search(cx: &mut TestAppContext) {
    let (_host, cx) = picker_host(cx);
    open_add(cx);
    dispatch(
        cx,
        Keystroke {
            key: "a".into(),
            key_char: Some("日本".into()),
            ..Default::default()
        },
    );
    assert_eq!(add_value(cx).as_deref(), Some("日本"));
}

#[gpui::test]
fn paste_types_into_the_search(cx: &mut TestAppContext) {
    let (host, cx) = picker_host(cx);
    open_add(cx);
    cx.write_to_clipboard(ClipboardItem::new_string("mo\nds".into()));
    cx.simulate_keystrokes("secondary-v");
    let tree = draw(cx);
    let add = tree.find("ComboBox", "Add").unwrap();
    assert_eq!(add.value.as_deref(), Some("mo ds"));
    assert_eq!(add.expanded, Some(true));
    assert!(host.read_with(cx, |h, _| h.added.is_empty()));
}

#[gpui::test]
fn enter_with_no_match_keeps_the_search_open(cx: &mut TestAppContext) {
    let (host, cx) = picker_host(cx);
    cx.simulate_keystrokes("tab tab tab tab enter z z enter");
    let tree = draw(cx);
    assert_eq!(tree.find("ComboBox", "Add").unwrap().expanded, Some(true));
    assert!(host.read_with(cx, |h, _| h.added.is_empty()));
}
