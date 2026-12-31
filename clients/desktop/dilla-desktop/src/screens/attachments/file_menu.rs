//! What a moderator can do with one file of a message: the button and its menu, on a card, over a picture and in the large
//! view. And what a message says in place of its files that are gone.

use std::rc::Rc;

use dilla_client::features::attachments::{
    ATTACHMENT_CAP, AttachmentKind, attachment_kind, safe_name,
};
use dilla_client::features::moderation::may_remove_file;
use dilla_client::state::messages::{Attachment, FileState, Gone};
use dilla_client::state::{ChannelId, TimelineItem, TimelineItemState};
use dilla_desktop_ui::components::action_menu::{ActionMenu, MenuItem, opens_context_menu};
use dilla_desktop_ui::components::attachments::more_button::MoreButton;
use dilla_desktop_ui::icon_names::IconName;
use gpui::{
    AnyElement, App, Entity, FocusHandle, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, Point, SharedString, Styled, Window, div, px,
};

use super::ui;
use crate::screens::channel_list::keyboard_menu_at;
use crate::screens::messages::row_menu::Run;
use crate::screens::messages::ui::{self as messages, MessageUi};
use crate::screens::messages::{id_of, probe};
use crate::slots::SlotCx;
use crate::strings::{t, tf};

const OPEN: &str = "open";
const SAVE: &str = "save";
const REMOVE: &str = "remove";

/// A menu over the large view's layer.
const OVER_LARGE: usize = 6;
/// And over its button.
const OVER_BAR: f32 = 4.0;

/// The open menu of a file.
#[derive(Clone)]
pub struct FileMenu {
    /// The message's row, and the file's place in it.
    pub row: String,
    pub index: u32,
    /// It is the large view's.
    pub large: bool,
    at: Point<Pixels>,
    back: Option<FocusHandle>,
}

impl FileMenu {
    /// Whether `items` still show the file.
    pub fn stands_in(&self, items: &[&TimelineItem]) -> bool {
        let row = items.iter().find(|i| i.key == self.row);
        let file = row.and_then(|i| i.attachments.iter().find(|a| a.index == self.index));
        file.is_some_and(|a| a.state == FileState::Present)
    }
}

/// Where the focus can be on a file: its picture, and the button of its menu.
#[derive(Clone)]
pub struct FileFocus {
    pub picture: FocusHandle,
    pub more: FocusHandle,
}

/// The entries of `item`'s menu; none for whom there is no menu.
pub fn file_menu(item: &Attachment, may_remove: bool) -> Vec<MenuItem> {
    if !may_remove || item.state != FileState::Present {
        return Vec::new();
    }
    let fits = item.size <= ATTACHMENT_CAP;
    let mut out = Vec::new();
    if fits && attachment_kind(&item.mime) == AttachmentKind::Image {
        out.push(MenuItem::new(OPEN, t("shell.attachment.menu.open")));
    }
    if fits {
        out.push(MenuItem::new(SAVE, t("shell.attachment.menu.save")));
    }
    let remove = MenuItem::new(REMOVE, t("shell.message.moderateRemove")).danger();
    let first = out.is_empty();
    out.push(if first { remove } else { remove.sep() });
    out
}

/// The menu of one file, for somebody who may remove it.
pub struct FileActions {
    messages: Entity<MessageUi>,
    ctx: SlotCx,
    item: Rc<TimelineItem>,
    index: u32,
    name: String,
    entries: Vec<MenuItem>,
    open: Option<Run>,
    save: Option<Run>,
    pub focus: FileFocus,
}

impl FileActions {
    /// Of a file of `item` in `channel`, which the large view shows also when another conversation is open. `None` where the
    /// viewer has no menu. `open` and `save` do what the file's own controls do.
    pub fn of(
        ctx: &SlotCx,
        channel: Option<ChannelId>,
        item: &Rc<TimelineItem>,
        file: &Attachment,
        (open, save): (Option<Run>, Option<Run>),
        window: &Window,
        cx: &mut App,
    ) -> Option<Self> {
        let channel = channel?;
        let entries = file_menu(file, may_remove_file(&ctx.state, channel, item));
        if entries.is_empty() {
            return None;
        }
        let messages = messages::handle(window, cx)?;
        let place = (item.key.clone(), file.index);
        let focus = messages.update(cx, |u, cx| {
            let made = || FileFocus {
                picture: cx.focus_handle(),
                more: cx.focus_handle(),
            };
            u.file_focus.entry(place).or_insert_with(made).clone()
        });
        Some(Self {
            messages,
            ctx: SlotCx {
                channel: Some(channel),
                ..ctx.clone()
            },
            item: item.clone(),
            index: file.index,
            name: safe_name(&file.name, t("shell.attachment.unnamed")),
            entries,
            open,
            save,
            focus,
        })
    }

    fn shown(&self, large: bool, cx: &App) -> Option<FileMenu> {
        let here =
            |m: &FileMenu| m.large == large && m.index == self.index && m.row == self.item.key;
        self.messages.read(cx).file_menu.clone().filter(here)
    }

    /// Opens the menu at `at`; closed again, the focus goes to `back`.
    fn opener(
        &self,
        large: bool,
    ) -> impl Fn(Point<Pixels>, Option<FocusHandle>, &mut App) + Clone + use<> {
        let (messages, row, index) = (self.messages.clone(), self.item.key.clone(), self.index);
        move |at, back, cx| {
            messages.update(cx, |u, cx| {
                u.links.close_menu();
                u.menu = None;
                u.row_menu = None;
                u.file_menu = Some(FileMenu {
                    row: row.clone(),
                    index,
                    large,
                    at,
                    back,
                });
                cx.notify();
            });
            cx.refresh_windows();
        }
    }

    pub fn button(&self, large: bool, focus: &FocusHandle, cx: &App) -> MoreButton {
        let (open, back) = (self.opener(large), focus.clone());
        let id = if large {
            "lightbox-more".into()
        } else {
            format!("attachment-{}-{}-more", self.item.key, self.index).into()
        };
        MoreButton {
            id,
            label: tf("shell.attachment.more", &[("name", &self.name)]).into(),
            focus: focus.clone(),
            open: self.shown(large, cx).is_some(),
            on_open: Rc::new(move |drawn, _, cx| {
                let at = if large {
                    drawn.top_right()
                } else {
                    drawn.bottom_left()
                };
                open(at, Some(back.clone()), cx);
            }),
            probe: probe(if large {
                "lightbox-more"
            } else {
                id_of(
                    &format!("attachment-{}-more", self.item.key),
                    self.index as usize,
                )
            }),
        }
    }

    /// Opens the dialog that removes the file.
    fn asker(&self) -> impl Fn(&mut Window, &mut App) + use<> {
        let (messages, ctx, item) = (self.messages.clone(), self.ctx.clone(), self.item.clone());
        let (index, more) = (self.index, self.focus.more.clone());
        move |window, cx| {
            let row = messages.read(cx).row_focus.get(&item.key).cloned();
            messages.update(cx, |u, cx| {
                u.ask_remove_file(&ctx, &item, index, (row, more.clone()), window, cx);
            });
        }
    }

    pub fn menu(&self, large: bool, cx: &App) -> Option<AnyElement> {
        let open = self.shown(large, cx)?;
        let (messages, ask) = (self.messages.clone(), self.asker());
        let (on_open, on_save) = (self.open.clone(), self.save.clone());
        let close = {
            let messages = messages.clone();
            move |cx: &mut App| {
                messages.update(cx, |u, cx| {
                    u.file_menu = None;
                    cx.notify();
                });
                cx.refresh_windows();
            }
        };
        let closed = close.clone();
        let label = tf("shell.attachment.menu", &[("name", &self.name)]);
        let mut entries = self.entries.clone();
        entries.retain(|e| !(large && e.id == OPEN));
        let menu = ActionMenu::new("file-menu", label, entries)
            .open(true)
            .at(open.at)
            .no_trigger(open.back.as_ref())
            .on_open_change(move |open, _, cx| {
                if !open {
                    closed(cx);
                }
            })
            .on_select(move |id, window, cx| {
                close(cx);
                match id {
                    OPEN => run(&on_open, window, cx),
                    SAVE => run(&on_save, window, cx),
                    REMOVE => {
                        // The dialog has the keys to itself.
                        if large {
                            ui::close_lightbox(cx);
                        }
                        ask(window, cx);
                    }
                    _ => {}
                }
            });
        let menu = if large {
            menu.priority(OVER_LARGE).above(px(OVER_BAR))
        } else {
            menu
        };
        Some(menu.into_any_element())
    }

    /// The `card` of the file with its menu, which also a right-click and the menu keys open. `over`: the card is a picture
    /// and has the button over it; any other has it among its own.
    pub fn around(self, card: AnyElement, over: bool, window: &Window, cx: &App) -> AnyElement {
        self.laid(over, window, cx)(card)
    }

    /// [`Self::around`] of a card that is not a picture, and not made yet.
    pub fn around_later(
        self,
        window: &Window,
        cx: &App,
    ) -> impl FnOnce(AnyElement) -> AnyElement + use<> {
        self.laid(false, window, cx)
    }

    fn laid(
        self,
        over: bool,
        window: &Window,
        cx: &App,
    ) -> impl FnOnce(AnyElement) -> AnyElement + use<> {
        let group = SharedString::from(format!("file-{}-{}", self.item.key, self.index));
        let menu = self.menu(false, cx);
        let button = over.then(|| {
            let FileFocus { picture, more } = &self.focus;
            let near = picture.is_focused(window) || more.is_focused(window) || menu.is_some();
            let button = self.button(false, more, cx);
            button.on_tile(group.clone(), near)
        });
        let (open, by_key) = (self.opener(false), self.opener(false));
        let (more, drawn) = (
            self.focus.more.clone(),
            Rc::new(std::cell::Cell::new(gpui::Bounds::default())),
        );
        let keep = drawn.clone();
        let around = div()
            .relative()
            .group(group)
            .on_mouse_down(MouseButton::Right, move |e, _, cx| {
                cx.stop_propagation();
                open(e.position, Some(more.clone()), cx);
            })
            .on_key_down(move |event, window, cx| {
                let m = &event.keystroke.modifiers;
                if opens_context_menu(&event.keystroke) && !(m.alt || m.control || m.platform) {
                    cx.stop_propagation();
                    by_key(keyboard_menu_at(drawn.get()), window.focused(cx), cx);
                }
            });
        let place = gpui::canvas(move |bounds, _, _| keep.set(bounds), |_, _, _, _| {})
            .absolute()
            .inset_0();
        move |card| {
            around
                .child(card)
                .children(button)
                .children(menu)
                .child(place)
                .into_any_element()
        }
    }
}

fn run(what: &Option<Run>, window: &mut Window, cx: &mut App) {
    if let Some(run) = what {
        run(window, cx);
    }
}

/// The files of a message that are not shown, all for one cause.
pub struct Place {
    pub icon: IconName,
    pub words: String,
    /// They may be shown yet: this device is finding out.
    pub checking: bool,
}

/// Each cause has a place of its own, so that every count is true and a moderator is named for the checked removals only.
const CAUSES: [(FileState, IconName, &str, &str); 4] = [
    (
        FileState::Removed,
        IconName::FileX,
        "shell.attachment.removed",
        "shell.attachment.removed.many",
    ),
    (
        FileState::RemovalUnchecked,
        IconName::FileX,
        "shell.attachment.removedUnchecked",
        "shell.attachment.removedUnchecked.many",
    ),
    (
        FileState::Unchecked,
        IconName::File,
        "shell.attachment.hidden",
        "shell.attachment.hidden.many",
    ),
    (
        FileState::Waiting,
        IconName::History,
        "shell.attachment.checking",
        "shell.attachment.checking.many",
    ),
];

fn count(item: &TimelineItem, state: FileState) -> usize {
    item.attachments.iter().filter(|a| a.state == state).count()
}

/// What stands in `item` in place of its files that are not shown.
pub fn places(item: &TimelineItem) -> Vec<Place> {
    let place = |(state, icon, one, many)| {
        let words = match count(item, state) {
            0 => return None,
            1 => t(one).to_owned(),
            n => tf(many, &[("n", &n.to_string())]),
        };
        Some(Place {
            icon,
            words,
            checking: state == FileState::Waiting,
        })
    };
    CAUSES.into_iter().filter_map(place).collect()
}

/// The same for the row's spoken name, each in brackets. `None` while nothing is gone; what is being checked says so itself.
pub fn places_said(item: &TimelineItem) -> Option<String> {
    let one = count(item, FileState::Removed) == 1;
    let settled = places(item).into_iter().filter(|p| !p.checking);
    let mut said: Vec<String> = settled.map(|p| aside(&p.words)).collect();
    if one {
        said[0] = aside(t("shell.attachment.removed.said"));
    }
    (!said.is_empty()).then(|| said.join(" "))
}

/// `words` in brackets, two sentences as one.
fn aside(words: &str) -> String {
    let one = words.trim_end_matches('.').replace(". This", ", this");
    format!("({one})")
}

/// What the large view shows of a picture now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picture {
    Here,
    /// It went, by itself or with its message.
    Gone(Gone),
    /// Nobody removed it: its message cannot be read here.
    Unread,
}

/// The picture `index` of `item`, a message that may not be loaded any more.
pub fn picture_now(item: Option<&TimelineItem>, index: u32) -> Picture {
    let Some(item) = item else {
        return Picture::Here;
    };
    if item.state != TimelineItemState::Ok {
        return item.gone().map_or(Picture::Unread, Picture::Gone);
    }
    match item.attachments.iter().find(|a| a.index == index) {
        Some(a) if a.state == FileState::Removed => Picture::Gone(Gone::ByModerator),
        Some(a) if a.state == FileState::RemovalUnchecked => Picture::Gone(Gone::Unverified),
        _ => Picture::Here,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::router::Route;
    use crate::screens::messages::removal::tests::{
        alerts, answer_with, focused, message, nodes, press, publish, says, shell_of, type_reason,
    };
    use crate::screens::messages::ui::{ModPhase, RemovalSubject};
    use crate::screens::shell::ShellView;
    use dilla_client::features::moderation::{Evidence, Refusal, Removal};
    use dilla_client::state::messages::{REMOVAL_UNVERIFIED, REMOVED_BY_MODERATOR};
    use dilla_client::state::reports::Features;
    use dilla_client::state::{ChannelGroupState, Timeline, UserId};
    use gpui::accesskit::Role;
    use gpui::{Modifiers, MouseDownEvent, TestAppContext, VisualTestContext};

    fn file(index: u32, name: &str, mime: &str) -> Attachment {
        Attachment {
            index,
            size: 39,
            mime: mime.into(),
            name: name.into(),
            state: FileState::Present,
        }
    }

    const KINDS: [(&str, &str); 4] = [
        ("map.png", "image/png"),
        ("loot-list.txt", "text/plain"),
        ("song.wav", "audio/wav"),
        ("raid.webm", "video/webm"),
    ];

    /// A channel of the viewer's server with somebody's message of a file of each kind, on a host with `features`.
    fn shell_with(
        cx: &mut TestAppContext,
        features: u64,
        change: impl FnOnce(&mut dilla_client::state::AppState),
    ) -> (
        SlotCx,
        Entity<ShellView>,
        Entity<MessageUi>,
        &mut VisualTestContext,
    ) {
        let (ctx, shell, ui, vcx) = shell_of(cx, |s| {
            s.reports.features = Features::from_bits(features);
            let mut item = message(3);
            let kinds = KINDS.iter().enumerate();
            item.attachments = kinds
                .map(|(n, (name, mime))| file(n as u32, name, mime))
                .collect();
            let log = Timeline {
                channel_id: ChannelId([2; 16]),
                group: ChannelGroupState::Active,
                items: vec![item],
                has_earlier: false,
            };
            s.timelines.insert(log.channel_id, log);
            change(s);
        });
        vcx.simulate_resize(gpui::size(
            gpui::Pixels::from(1400.0),
            gpui::Pixels::from(1400.0),
        ));
        // Drawn until the log has its place.
        nodes(vcx);
        (ctx, shell, ui, vcx)
    }

    /// Where the button of file `n` is.
    fn button(n: u32, vcx: &mut VisualTestContext) -> Option<gpui::Bounds<Pixels>> {
        let id: &'static str = Box::leak(format!("attachment-{}-{n}-more", message(3).key).into());
        vcx.debug_bounds(id)
    }

    fn entries(vcx: &mut VisualTestContext) -> Vec<String> {
        let nodes = nodes(vcx).into_iter();
        let entry = |(role, name, _)| (role == Role::MenuItem).then_some(name);
        nodes.filter_map(entry).collect()
    }

    fn focus(n: u32, ui: &Entity<MessageUi>, vcx: &mut VisualTestContext) -> FileFocus {
        ui.read_with(vcx, |u, _| u.file_focus[&(message(3).key, n)].clone())
    }

    fn click(at: gpui::Point<Pixels>, vcx: &mut VisualTestContext) {
        vcx.simulate_click(at, Modifiers::none());
        vcx.run_until_parked();
    }

    /// Enter, down and up again: a button acts on the second.
    fn enter(vcx: &mut VisualTestContext) {
        vcx.simulate_keystrokes("enter");
        let keystroke = gpui::Keystroke::parse("enter").unwrap();
        vcx.simulate_event(gpui::KeyUpEvent { keystroke });
    }

    /// Picks the entry `name` of the open menu by the keyboard.
    fn pick(name: &str, vcx: &mut VisualTestContext) {
        let at = entries(vcx).iter().position(|e| e == name);
        let at = at.unwrap_or_else(|| panic!("no {name} among {:?}", nodes(vcx)));
        for _ in 0..at {
            vcx.simulate_keystrokes("down");
        }
        enter(vcx);
        vcx.run_until_parked();
    }

    #[gpui::test]
    fn a_moderator_gets_more_actions_on_a_tile_and_a_card(cx: &mut TestAppContext) {
        let (_, _, ui, vcx) = shell_with(cx, 2, |_| {});
        let said = says(vcx);
        for (n, (name, _)) in KINDS.iter().enumerate() {
            assert!(
                said.contains(&format!("more actions for {name}")),
                "{said:?}"
            );
            let at = button(n as u32, vcx).expect(name);
            click(at.center(), vcx);
            let last = ["save", "remove for everyone"].map(str::to_owned);
            let all = entries(vcx);
            assert!(all.ends_with(&last), "{name}: {all:?}");
            assert_eq!(
                all.len(),
                if n == 0 { 3 } else { 2 },
                "{name}: only a picture opens"
            );
            assert!(says(vcx).contains(&format!("actions for {name}")));
            vcx.simulate_keystrokes("escape");
            vcx.run_until_parked();
            assert_eq!(entries(vcx), Vec::<String>::new());
            let more = focus(n as u32, &ui, vcx).more;
            assert!(vcx.update(|w, _| more.is_focused(w)), "{name}");
        }
    }

    /// A right-click and the menu keys open the file's own menu, not that of the message.
    #[gpui::test]
    fn a_right_click_and_the_menu_keys_open_the_files_menu(cx: &mut TestAppContext) {
        let (_, _, ui, vcx) = shell_with(cx, 2, |_| {});
        let at = button(0, vcx).unwrap().origin
            - gpui::point(gpui::Pixels::from(40.0), gpui::Pixels::from(-60.0));
        vcx.simulate_event(MouseDownEvent {
            position: at,
            button: MouseButton::Right,
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        });
        vcx.run_until_parked();
        let of_the_file = ["open", "save", "remove for everyone"];
        assert_eq!(entries(vcx), of_the_file);
        vcx.simulate_keystrokes("escape");
        for keys in ["shift-f10", "menu"] {
            let picture = focus(0, &ui, vcx).picture;
            vcx.update(|w, cx| w.focus(&picture, cx));
            vcx.run_until_parked();
            vcx.simulate_keystrokes(keys);
            vcx.run_until_parked();
            assert_eq!(entries(vcx), of_the_file, "{keys}");
            vcx.simulate_keystrokes("escape");
            vcx.run_until_parked();
            assert!(vcx.update(|w, _| picture.is_focused(w)), "{keys}");
        }
    }

    #[gpui::test]
    fn a_member_has_no_file_menu(cx: &mut TestAppContext) {
        // A member; a moderator on a host that cannot do it; and the author.
        let member =
            |s: &mut dilla_client::state::AppState| s.communities[0].owner = UserId([9; 16]);
        let author = |s: &mut dilla_client::state::AppState| {
            let log = s.timelines.values_mut().next().unwrap();
            log.items[0].sender_user = s.account.user_id;
            log.items[0].own = true;
        };
        type Change = fn(&mut dilla_client::state::AppState);
        let cases: [(u64, Change); 3] = [(2, member), (1, |_| {}), (2, author)];
        for (features, change) in cases {
            let (_, _, ui, vcx) = shell_with(cx, features, change);
            let said = says(vcx);
            assert!(said.iter().any(|s| s == "save loot-list.txt"), "{said:?}");
            assert!(
                !said.iter().any(|s| s.starts_with("more actions for ")),
                "{said:?}"
            );
            assert!((0..4).all(|n| button(n, vcx).is_none()));
            assert!(ui.read_with(vcx, |u, _| u.file_focus.is_empty()));
        }
    }

    const BODY: &str = "loot-list.txt (39 B) is removed from 06060606\u{2019}s message in #general for everyone and deleted from the host. The rest of the message stays.";

    /// Asks to remove the text file, through its menu.
    fn ask(vcx: &mut VisualTestContext) {
        let at = button(1, vcx).unwrap();
        click(at.center(), vcx);
        pick("remove for everyone", vcx);
    }

    #[gpui::test]
    fn the_file_dialog_walks_its_states(cx: &mut TestAppContext) {
        let (_, _, ui, vcx) = shell_with(cx, 2, |_| {});
        let has = |words: &str, vcx: &mut VisualTestContext| {
            let said = says(vcx);
            assert!(said.iter().any(|s| s == words), "{words}: {said:?}");
        };
        ask(vcx);
        ui.read_with(vcx, |u, _| {
            let m = u.moderating.as_ref().unwrap();
            assert_eq!(format!("{:?}", m.subject), "File", "no name in a log");
        });
        for words in [
            "Remove this file for everyone?",
            BODY,
            "Copies someone already saved stay with them. This cannot be undone.",
            "Kept in the moderation log for 90 days, for people with View audit log. The file\u{2019}s name is not kept.",
        ] {
            has(words, vcx);
        }
        assert!(
            !says(vcx)
                .iter()
                .any(|s| s.contains("The message, so you can see"))
        );
        // Cancel gives the file's button the focus.
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        let more = focus(1, &ui, vcx).more;
        assert!(vcx.update(|w, _| more.is_focused(w)));

        ask(vcx);
        type_reason("an address", vcx);
        let refusals = [
            (
                Refusal::NotAllowed,
                "You can\u{2019}t remove this file. Your role must be above the author\u{2019}s, and you need Manage messages in this channel.",
            ),
            (
                Refusal::Clock,
                "This device\u{2019}s clock was ahead when you signed in, so it can\u{2019}t remove files yet. Nothing was removed. If the clock was an hour ahead, try again an hour after you signed in.",
            ),
            (
                Refusal::Other,
                "The server refused this. Nothing was removed. Try again.",
            ),
        ];
        for (why, words) in refusals {
            answer_with(&ui, Removal::Rejected(why), Evidence::Unknown, vcx);
            assert_eq!(alerts(vcx), [words]);
        }
        // The file stays whatever is tried here: Remove says so, and typing another reason does not bring it back.
        let stays = [
            (
                Refusal::NotTheAuthors,
                "Somebody else uploaded this file, so it stays on the host. Nothing was removed.",
            ),
            (
                Refusal::ShownElsewhere,
                "Another message in this channel shows this file too, so it stays. Remove that message first, or remove this whole message.",
            ),
        ];
        for (why, words) in stays {
            answer_with(&ui, Removal::Rejected(why), Evidence::Unknown, vcx);
            assert_eq!(focused(&ui, vcx), "cancel", "{why:?}");
            type_reason("!", vcx);
            assert_eq!(alerts(vcx), [words]);
            let remove = nodes(vcx).into_iter().find(|(_, name, _)| name == "Remove");
            assert_eq!(remove.unwrap().2, "This file cannot be removed by itself.");
            press("message-moderate-confirm", vcx);
            let phase = ui.read_with(vcx, |u, _| u.moderating.as_ref().unwrap().phase);
            assert_eq!(phase, ModPhase::Confirm, "{why:?}: nothing is sent");
        }
        let ends = [
            (
                Removal::Unknown,
                Evidence::Unknown,
                "Not confirmed yet",
                "Dilla could not confirm whether the file was removed. Check again with this same request; do not start another removal.",
            ),
            (
                Removal::Accepted,
                Evidence::Pending,
                "File removed.",
                "Your reason has not reached the moderation log yet. Try again to check or send it again.",
            ),
            (
                Removal::Accepted,
                Evidence::Rejected,
                "File removed.",
                "The moderation log did not take your reason, so it was not kept.",
            ),
            (
                Removal::Accepted,
                Evidence::NoBot,
                "File removed.",
                "This server keeps no moderation log, so neither your reason nor the file\u{2019}s name is kept.",
            ),
            // After a lost answer only the next one ends the doubt.
            (
                Removal::Accepted,
                Evidence::Unknown,
                "File removed.",
                "Dilla could not confirm that your reason reached the moderation log. Try again to check or send it again.",
            ),
            (
                Removal::Accepted,
                Evidence::Accepted,
                "File removed.",
                "Your reason is in the moderation log.",
            ),
        ];
        for (removal, evidence, title, words) in ends {
            answer_with(&ui, removal, evidence, vcx);
            has(title, vcx);
            has(words, vcx);
        }
        let row = ui.read_with(vcx, |u, _| u.row_focus[&message(3).key].clone());
        press("message-moderate-confirm", vcx);
        assert!(
            vcx.update(|w, _| row.is_focused(w)),
            "the file is gone: its message"
        );
    }

    /// The log's sentence is the file's too, and binds as the message's does.
    #[gpui::test]
    fn the_file_dialog_promises_no_log_where_there_is_none(cx: &mut TestAppContext) {
        use crate::screens::messages::removal::tests::no_bot;
        let (_, _, ui, vcx) = shell_with(cx, 2, |s| {
            let server = s.communities[0].id;
            s.bot.catalogs.insert(server, no_bot());
        });
        ask(vcx);
        let none = "This server keeps no moderation log.";
        assert!(says(vcx).iter().any(|s| s == none), "{:?}", says(vcx));
        assert!(vcx.debug_bounds("moderation-reason").is_none());
        // A Bot comes before the press.
        let logged = vcx.update(|window, cx| {
            ui.update(cx, |u, cx| {
                let ctx = u.ctx.as_mut().unwrap();
                let mut state = (*ctx.state).clone();
                state.bot.catalogs.clear();
                ctx.state = std::sync::Arc::new(state);
                u.remove_for_everyone(window, cx);
                u.moderating.as_ref().and_then(|m| m.sent_logged)
            })
        });
        assert_eq!(logged, Some(false));
    }

    /// Somebody else removed it, by itself or with its message, while the dialog asks.
    #[gpui::test]
    fn a_file_that_goes_while_the_dialog_asks_leaves_it(cx: &mut TestAppContext) {
        const GONE: &str =
            "This file is already gone, or you can no longer see the channel. Nothing was removed.";
        for whole in [false, true] {
            let (ctx, shell, ui, vcx) = shell_with(cx, 2, |_| {});
            ask(vcx);
            assert!(says(vcx).iter().any(|s| s == BODY));
            publish(
                (&ctx, &shell),
                |i| match whole {
                    true => i.state = TimelineItemState::Deleted,
                    false => i.attachments[1] = removed(1, FileState::Removed),
                },
                vcx,
            );
            assert!(alerts(vcx).is_empty());
            assert!(says(vcx).iter().any(|s| s == GONE));
            assert!(
                !says(vcx).iter().any(|s| s == BODY),
                "its name is not shown"
            );
            let gone = ui.read_with(vcx, |u, _| {
                let m = u.moderating.as_ref().unwrap();
                m.phase == ModPhase::Gone && matches!(m.subject, RemovalSubject::File(_))
            });
            assert!(gone);
        }
    }

    fn removed(index: u32, state: FileState) -> Attachment {
        Attachment {
            size: 0,
            state,
            ..file(index, "", "text/plain")
        }
    }

    fn item(states: &[FileState]) -> TimelineItem {
        let mut item = message(3);
        let files = states.iter().enumerate();
        item.attachments = files.map(|(n, s)| removed(n as u32, *s)).collect();
        item
    }

    /// f19: the row of a message that a moderator removed names a moderator, and keeps its count of replies; a reply to it
    /// says the same of it.
    #[gpui::test]
    fn the_row_keeps_its_replies_and_says_who(cx: &mut TestAppContext) {
        use dilla_client::state::messages::{Quoted, ReplyRef};
        let cases = [
            (
                REMOVED_BY_MODERATOR,
                Gone::ByModerator,
                "message removed by a moderator",
                "the original message was removed by a moderator",
            ),
            (
                REMOVAL_UNVERIFIED,
                Gone::Unverified,
                "message removed. This device could not check who removed it.",
                "the original message was removed. This device could not check who removed it.",
            ),
            (
                "",
                Gone::ByAuthor,
                "message deleted",
                "the original message was deleted",
            ),
        ];
        for (reason, gone, row, quote) in cases {
            let (ctx, _, _, vcx) = shell_with(cx, 2, |s| {
                let log = s.timelines.values_mut().next().unwrap();
                let item = &mut log.items[0];
                item.state = TimelineItemState::Deleted;
                item.reason = reason.into();
                (item.body, item.attachments) = (String::new(), Vec::new());
                let root = item.msg_id.unwrap();
                let mut reply = message(9);
                reply.reply = Some(ReplyRef {
                    msg_id: root,
                    state: Quoted::Gone(gone),
                    sender_user: item.sender_user,
                    excerpt: String::new(),
                    seq: None,
                });
                log.items.push(reply);
                let channel = log.channel_id;
                let count = dilla_client::state::threads::ThreadSummary {
                    count: 1,
                    last_ts: 0,
                    unread: 0,
                    mentions: 0,
                };
                let of_root = [(root, count)].into_iter().collect();
                s.threads.summaries.insert(channel, of_root);
            });
            let said = says(vcx);
            assert!(
                said.iter().any(|s| s.ends_with(&format!(": {row}"))),
                "{said:?}"
            );
            assert!(said.iter().any(|s| s.starts_with("1 reply")), "{said:?}");
            let log = ctx
                .channel
                .and_then(|c| ctx.state.timelines.get(&c))
                .unwrap();
            let reply = log.items[1].reply.as_ref().unwrap();
            let quoted = crate::screens::threads::quoted;
            assert_eq!(quoted(&ctx.state, ctx.channel, ctx.community, reply), quote);
        }
    }

    #[gpui::test]
    fn the_placeholder_counts_and_is_spoken(cx: &mut TestAppContext) {
        use FileState::Removed;
        for (n, place, said) in [
            (
                1,
                "file removed by a moderator",
                "(1 file removed by a moderator)",
            ),
            (
                3,
                "3 files removed by a moderator",
                "(3 files removed by a moderator)",
            ),
        ] {
            assert_eq!(words(&vec![Removed; n]), [place]);
            let (_, _, _, vcx) = shell_with(cx, 0, |s| {
                let log = s.timelines.values_mut().next().unwrap();
                let files = &mut log.items[0].attachments;
                files.truncate(1);
                files.extend((1..=n as u32).map(|i| removed(i, Removed)));
            });
            let rows: Vec<String> = says(vcx);
            assert!(
                rows.iter().any(|s| s.ends_with(&format!("spam {said}"))),
                "{rows:?}"
            );
            assert!(
                rows.iter().any(|s| s == "open map.png"),
                "the other file stays"
            );
        }
        assert_eq!(places_said(&message(3)), None);
    }

    fn words(states: &[FileState]) -> Vec<String> {
        let places = places(&item(states)).into_iter();
        places.map(|p| p.words).collect()
    }

    /// A place for each cause: a moderator is named for the checked removals and for no other file, and where nothing is
    /// known nothing is called removed.
    #[test]
    fn each_cause_has_its_own_place() {
        use FileState::{Present, RemovalUnchecked, Removed, Unchecked, Waiting};
        let one = [
            (Removed, "file removed by a moderator"),
            (
                RemovalUnchecked,
                "file removed. This device could not check who removed it.",
            ),
            (
                Unchecked,
                "file not shown. This device could not check whether it was removed.",
            ),
            (Waiting, "checking 1 file\u{2026}"),
        ];
        for (state, place) in one {
            assert_eq!(words(&[Present, state]), [place]);
        }
        let all = [
            Waiting,
            Unchecked,
            RemovalUnchecked,
            Removed,
            Present,
            RemovalUnchecked,
            Removed,
            Unchecked,
            Removed,
            Waiting,
        ];
        assert_eq!(
            words(&all),
            [
                "3 files removed by a moderator",
                "2 files removed. This device could not check who removed them.",
                "2 files not shown. This device could not check whether they were removed.",
                "checking 2 files\u{2026}",
            ]
        );
        assert_eq!(words(&[Present]), Vec::<String>::new());
        let said = |states: &[FileState]| places_said(&item(states));
        let expected = "(3 files removed by a moderator) (2 files removed, this device could not check who removed them) (2 files not shown, this device could not check whether they were removed)";
        assert_eq!(said(&all).as_deref(), Some(expected));
        let expected = "(1 file removed by a moderator) (file not shown, this device could not check whether it was removed)";
        assert_eq!(said(&[Removed, Unchecked]).as_deref(), Some(expected));
        assert_eq!(said(&[Present, Waiting]), None, "it says so itself");
    }

    /// While the device finds out, one line says so in place of the cards, and there is nothing to press.
    #[gpui::test]
    fn files_that_are_being_checked_are_one_line(cx: &mut TestAppContext) {
        let (_, _, _, vcx) = shell_with(cx, 2, |s| {
            let log = s.timelines.values_mut().next().unwrap();
            for file in &mut log.items[0].attachments {
                file.state = FileState::Waiting;
            }
        });
        let status = |(role, name, _): (Role, String, _)| (role == Role::Status).then_some(name);
        let said: Vec<String> = nodes(vcx).into_iter().filter_map(status).collect();
        assert!(
            said.iter().any(|s| s == "checking 4 files\u{2026}"),
            "{said:?}"
        );
        let said = says(vcx);
        let names = |n: &&str| said.iter().any(|s| s.contains(*n));
        assert!(
            !["save", "map.png", "song.wav"].iter().any(names),
            "{said:?}"
        );
    }

    /// What plays a file stops when the file goes, whichever conversation is open; that of another file goes on.
    #[gpui::test]
    fn a_removed_file_stops_playing(cx: &mut TestAppContext) {
        use super::ui::{CardKey, ImageKey, Player, Slot};
        for elsewhere in [false, true] {
            let there = ChannelId([if elsewhere { 3 } else { 2 }; 16]);
            let (ctx, shell, _, vcx) = shell_with(cx, 2, |s| {
                if elsewhere {
                    let mut log = s.timelines.remove(&ChannelId([2; 16])).unwrap();
                    log.channel_id = there;
                    s.timelines.insert(there, log);
                }
            });
            let card = |index| CardKey {
                client: 0,
                channel: there,
                seq: 3,
                index,
            };
            let picture = ImageKey {
                client: 0,
                channel: there,
                seq: 3,
                index: 3,
                thumb: true,
            };
            vcx.update(|_, cx| {
                for index in [2, 3] {
                    ui::ui(cx).players.insert(card(index), Player::Loading);
                }
                ui::ui(cx).images.insert(picture, Slot::Failed);
            });
            let mut state = (*ctx.state).clone();
            let log = state.timelines.get_mut(&there).unwrap();
            log.items[0].attachments[3] = removed(3, FileState::Removed);
            shell.update(vcx, |s, cx| s.set_state(std::sync::Arc::new(state), cx));
            vcx.run_until_parked();
            vcx.update(|_, cx| {
                let u = ui::ui(cx);
                assert!(u.players.contains_key(&card(2)), "{elsewhere}");
                assert!(!u.players.contains_key(&card(3)), "{elsewhere}");
                assert!(!u.images.contains_key(&picture), "{elsewhere}");
            });
        }
    }

    /// Opens the picture large, by its tile.
    fn open_large(ui: &Entity<MessageUi>, vcx: &mut VisualTestContext) {
        let picture = focus(0, ui, vcx).picture;
        vcx.update(|window, cx| {
            window.focus(&picture, cx);
            let images = vec![(0, "map.png".to_owned(), 39)];
            ui::open_lightbox(None, ChannelId([2; 16]), 3, images, 0, window, cx);
        });
        vcx.run_until_parked();
    }

    /// The large view has the one Close there is.
    fn is_large(vcx: &mut VisualTestContext) -> bool {
        says(vcx).iter().any(|s| s == t("shell.lightbox.close"))
    }

    #[gpui::test]
    fn the_large_view_has_the_menu(cx: &mut TestAppContext) {
        let (_, _, ui, vcx) = shell_with(cx, 2, |_| {});
        open_large(&ui, vcx);
        let at = vcx.debug_bounds("lightbox-more").expect("beside Save");
        click(at.center(), vcx);
        assert_eq!(entries(vcx), ["save", "remove for everyone"], "it is open");
        // Escape closes the menu, and only then the picture.
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        assert!(entries(vcx).is_empty() && is_large(vcx));
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        let open = vcx.update(|_, cx| ui::ui(cx).lightbox.is_some());
        assert!(!is_large(vcx), "{open} {:?}", nodes(vcx));
        let of = focus(0, &ui, vcx);
        assert!(
            vcx.update(|w, _| of.picture.is_focused(w)),
            "back on the tile"
        );
        // The dialog takes the large view's place, and gives the focus to the file's own button.
        open_large(&ui, vcx);
        let at = vcx.debug_bounds("lightbox-more").unwrap();
        click(at.center(), vcx);
        pick("remove for everyone", vcx);
        assert!(!is_large(vcx));
        assert!(
            says(vcx)
                .iter()
                .any(|s| s == "Remove this file for everyone?")
        );
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        assert!(vcx.update(|w, _| of.more.is_focused(w)));
    }

    const RANDOM: ChannelId = ChannelId([3; 16]);

    /// #random beside #general, with a message that has files at the same places.
    fn random_too(s: &mut dilla_client::state::AppState) {
        let mut channel = s.channels[0].clone();
        (channel.id, channel.name) = (RANDOM, "random".into());
        s.channels.push(channel);
        let mut log = s.timelines[&ChannelId([2; 16])].clone();
        log.channel_id = RANDOM;
        log.items[0].msg_id = Some(dilla_client::state::MessageId([0x77; 16]));
        s.timelines.insert(RANDOM, log);
    }

    fn go_to_random(shell: &Entity<ShellView>, vcx: &mut VisualTestContext) {
        shell.update(vcx, |s, cx| s.select(RANDOM, cx));
        vcx.run_until_parked();
        nodes(vcx);
    }

    /// Whatever was open over a message closes with its channel: the next one's messages have the same places.
    #[gpui::test]
    fn another_channel_ends_the_large_view_and_each_menu(cx: &mut TestAppContext) {
        let (_, shell, ui, vcx) = shell_with(cx, 2, random_too);
        open_large(&ui, vcx);
        let at = vcx.debug_bounds("lightbox-more").unwrap();
        click(at.center(), vcx);
        assert_eq!(entries(vcx), ["save", "remove for everyone"]);
        go_to_random(&shell, vcx);
        assert!(!is_large(vcx));
        assert_eq!(entries(vcx), Vec::<String>::new());
        let (open, focused) = vcx.update(|window, cx| {
            let log = ui.read(cx).log_focus.clone().unwrap();
            (ui::ui(cx).lightbox.is_some(), log.is_focused(window))
        });
        assert!(!open && focused, "{open} {focused}");

        // The menu of a card, and that of a message.
        for of_the_message in [false, true] {
            let back = ChannelId([2; 16]);
            shell.update(vcx, |s, cx| s.select(back, cx));
            vcx.run_until_parked();
            nodes(vcx);
            if of_the_message {
                let row = ui.read_with(vcx, |u, _| u.row_focus[&message(3).key].clone());
                vcx.update(|w, cx| w.focus(&row, cx));
                vcx.run_until_parked();
                vcx.simulate_keystrokes("shift-f10");
                vcx.run_until_parked();
            } else {
                let at = button(1, vcx).unwrap();
                click(at.center(), vcx);
            }
            let last = entries(vcx).contains(&"remove for everyone".to_owned());
            assert!(last, "{of_the_message}: {:?}", entries(vcx));
            go_to_random(&shell, vcx);
            assert_eq!(entries(vcx), Vec::<String>::new(), "{of_the_message}");
        }
    }

    /// A page without a composer draws no large view, so nothing there would notice it: it closes as the page opens. Its keys
    /// would act on what nobody sees, and it would be back with its channel.
    #[gpui::test]
    fn every_other_page_ends_the_large_view(cx: &mut TestAppContext) {
        const VOICE: ChannelId = ChannelId([4; 16]);
        let (ctx, shell, ui, vcx) = shell_with(cx, 2, |s| {
            let mut voice = s.channels[0].clone();
            (voice.id, voice.name) = (VOICE, "longhouse".into());
            voice.kind = 1;
            s.channels.push(voice);
        });
        let community = ctx.state.communities[0].id;
        let voice = Route::Channel {
            community,
            channel: Some(VOICE),
        };
        for page in [voice, Route::Activity, Route::Dms] {
            open_large(&ui, vcx);
            let at = vcx.debug_bounds("lightbox-more").unwrap();
            click(at.center(), vcx);
            shell.update(vcx, |s, cx| s.navigate(page.clone(), cx));
            vcx.run_until_parked();
            nodes(vcx);
            let open = vcx.update(|_, cx| ui::ui(cx).lightbox.is_some());
            let menu = ui.read_with(vcx, |u, _| u.file_menu.is_some());
            assert!(!open && !menu, "{page:?}: {open} {menu}");
            shell.update(vcx, |s, cx| s.select(ChannelId([2; 16]), cx));
            vcx.run_until_parked();
            nodes(vcx);
            assert!(!is_large(vcx), "{page:?}");
        }
    }

    /// The large view's menu is that of the picture's channel, whichever is open.
    #[gpui::test]
    fn a_large_pictures_menu_acts_in_its_own_channel(cx: &mut TestAppContext) {
        let (ctx, _, ui, vcx) = shell_with(cx, 2, random_too);
        let of = ChannelId([2; 16]);
        let item = Rc::new(ctx.state.timelines[&of].items[0].clone());
        vcx.update(|window, cx| {
            let random = SlotCx {
                channel: Some(RANDOM),
                ..ctx.clone()
            };
            let file = &item.attachments[0];
            let none = (None, None);
            let actions = FileActions::of(&random, Some(of), &item, file, none, window, cx);
            actions.expect("a moderator there").asker()(window, cx);
            let asks = ui.read(cx).moderating.as_ref().unwrap();
            assert_eq!((asks.channel, asks.msg), (of, item.msg_id.unwrap()));
            assert_eq!(asks.place, "#general");
        });
    }

    /// The right goes while the large view's menu is open: the menu goes, and the keys are the view's again.
    #[gpui::test]
    fn a_right_that_goes_leaves_no_dead_menu(cx: &mut TestAppContext) {
        let (ctx, shell, ui, vcx) = shell_with(cx, 2, |_| {});
        open_large(&ui, vcx);
        let at = vcx.debug_bounds("lightbox-more").unwrap();
        click(at.center(), vcx);
        let mut state = (*ctx.state).clone();
        state.communities[0].owner = UserId([9; 16]);
        shell.update(vcx, |s, cx| s.set_state(std::sync::Arc::new(state), cx));
        vcx.run_until_parked();
        assert!(entries(vcx).is_empty() && is_large(vcx));
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        assert!(!is_large(vcx));
        assert!(ui.read_with(vcx, |u, _| u.file_menu.is_none()));
    }

    /// Once the file is removed, only what is said of the reason can change.
    #[gpui::test]
    fn an_answer_does_not_take_back_a_removal(cx: &mut TestAppContext) {
        let (_, _, ui, vcx) = shell_with(cx, 2, |_| {});
        ask(vcx);
        type_reason("an address", vcx);
        answer_with(&ui, Removal::Accepted, Evidence::Pending, vcx);
        for later in [Removal::Unknown, Removal::Rejected(Refusal::Other)] {
            answer_with(&ui, later, Evidence::Unknown, vcx);
            let words = "Dilla could not confirm that your reason reached the moderation log. Try again to check or send it again.";
            let said = says(vcx);
            assert!(said.iter().any(|s| s == words), "{later:?}: {said:?}");
        }
        answer_with(&ui, Removal::Accepted, Evidence::Accepted, vcx);
        let words = "Your reason is in the moderation log.";
        assert!(says(vcx).iter().any(|s| s == words));
    }

    #[gpui::test]
    fn a_picture_removed_while_open_says_so_and_focuses_close(cx: &mut TestAppContext) {
        let last = "It is no longer shown here or in the conversation.";
        let by_moderator = format!("This picture was removed by a moderator. {last}");
        let by_author = format!("This picture was removed. {last}");
        let unchecked =
            format!("This picture was removed. This device could not check who removed it. {last}");
        let file = |state| move |i: &mut TimelineItem| i.attachments[0] = removed(0, state);
        let with = |reason: &'static str| {
            move |i: &mut TimelineItem| {
                i.state = TimelineItemState::Deleted;
                i.reason = reason.into();
                i.attachments.clear();
            }
        };
        type Change = Box<dyn Fn(&mut TimelineItem)>;
        let unread = "This message could not be read on this device.".to_owned();
        let withdrawn = |i: &mut TimelineItem| {
            i.state = TimelineItemState::CannotRead;
            i.attachments.clear();
        };
        let cases: [(Change, &String); 6] = [
            // Nobody removed it: this device took the message back.
            (Box::new(withdrawn), &unread),
            (Box::new(file(FileState::Removed)), &by_moderator),
            (Box::new(file(FileState::RemovalUnchecked)), &unchecked),
            (Box::new(with(REMOVED_BY_MODERATOR)), &by_moderator),
            (Box::new(with(REMOVAL_UNVERIFIED)), &unchecked),
            (Box::new(with("")), &by_author),
        ];
        for (change, words) in cases {
            let (ctx, shell, ui, vcx) = shell_with(cx, 2, |_| {});
            open_large(&ui, vcx);
            publish((&ctx, &shell), change, vcx);
            let said = says(vcx);
            assert!(said.iter().any(|s| s.contains(words)), "{words}: {said:?}");
            let removed = said.iter().any(|s| s.contains("picture was removed"));
            assert_eq!(removed, *words != unread, "{said:?}");
            assert!(said.iter().any(|s| s == "Close"));
            assert!(
                !said
                    .iter()
                    .any(|s| s == "Save" || s == "more actions for map.png")
            );
            // Close has the focus, and gives it to the message.
            enter(vcx);
            vcx.run_until_parked();
            assert!(!is_large(vcx));
            let row = ui.read_with(vcx, |u, _| u.row_focus[&message(3).key].clone());
            assert!(vcx.update(|w, _| row.is_focused(w)));
        }
    }
}
