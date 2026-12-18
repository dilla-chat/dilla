//! The menu bar as a dbusmenu node tree plus an action table. Pure: no zbus, no `App`.

use std::collections::HashMap;

use gpui::{Action, Menu, MenuItem};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Kind {
    Standard,
    Separator,
    Submenu,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub id: i32,
    pub kind: Kind,
    /// Already mnemonic-escaped (`_` becomes `__`).
    pub label: String,
    pub enabled: bool,
    /// `Some(checked)` for a checked or checkable row.
    pub toggle: Option<bool>,
    pub children: Vec<Node>,
}

use crate::native::tray::escape;

/// What identifies a row across rebuilds: the labels of the menus above it, its own label, its kind, and which of
/// the identical siblings (two separators, say) it is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    path: Vec<String>,
    label: String,
    kind: Kind,
    occurrence: usize,
}

type Siblings = HashMap<(String, Kind), usize>;

/// The ids of the last build. A row keeps its id while its [`Key`] is unchanged; a new row gets the next number of a
/// counter that never goes back, so the id of a removed row is never handed to another row. The root is always 0.
#[derive(Debug, Default)]
pub struct Ids {
    by_key: HashMap<Key, i32>,
    last: i32,
}

struct Walk<'a> {
    previous: &'a HashMap<Key, i32>,
    last: i32,
    current: HashMap<Key, i32>,
    actions: HashMap<i32, Box<dyn Action>>,
}

impl Walk<'_> {
    fn id(&mut self, path: &[String], label: &str, kind: Kind, siblings: &mut Siblings) -> i32 {
        let seen = siblings
            .entry((label.to_owned(), kind.clone()))
            .or_default();
        let key = Key {
            path: path.to_vec(),
            label: label.to_owned(),
            kind,
            occurrence: *seen,
        };
        *seen += 1;
        let id = match self.previous.get(&key) {
            Some(id) => *id,
            None => {
                self.last += 1;
                self.last
            }
        };
        self.current.insert(key, id);
        id
    }

    fn menu(&mut self, menu: Menu, path: &[String], siblings: &mut Siblings) -> Node {
        let label = escape(&menu.name);
        let id = self.id(path, &label, Kind::Submenu, siblings);
        let mut below = path.to_vec();
        below.push(label.clone());
        Node {
            id,
            kind: Kind::Submenu,
            label,
            enabled: true,
            toggle: None,
            children: self.items(menu.items, &below),
        }
    }

    fn items(&mut self, items: Vec<MenuItem>, path: &[String]) -> Vec<Node> {
        let mut siblings = Siblings::new();
        let mut nodes = Vec::new();
        for item in items {
            match item {
                MenuItem::Separator => {
                    let id = self.id(path, "", Kind::Separator, &mut siblings);
                    nodes.push(Node {
                        id,
                        kind: Kind::Separator,
                        label: String::new(),
                        enabled: true,
                        toggle: None,
                        children: Vec::new(),
                    });
                }
                MenuItem::Submenu(menu) => nodes.push(self.menu(menu, path, &mut siblings)),
                MenuItem::SystemMenu(_) => {}
                MenuItem::Action {
                    name,
                    action,
                    checked,
                    disabled,
                    ..
                } => {
                    let label = escape(&name);
                    let id = self.id(path, &label, Kind::Standard, &mut siblings);
                    self.actions.insert(id, action);
                    nodes.push(Node {
                        id,
                        kind: Kind::Standard,
                        label,
                        enabled: !disabled,
                        toggle: checked.then_some(true),
                        children: Vec::new(),
                    });
                }
            }
        }
        nodes
    }
}

/// The root (id 0, a submenu) whose children are the menu bar's menus, and the actions by node id. Ids come from
/// `ids` (see [`Ids`]): a first build numbers depth first from 1, a rebuild keeps the id of every unchanged row, so a
/// click on a layout the shell cached never lands on a different row. The macOS-only Services menu is skipped.
pub fn build(menus: Vec<Menu>, ids: &mut Ids) -> (Node, HashMap<i32, Box<dyn Action>>) {
    let mut walk = Walk {
        previous: &ids.by_key,
        last: ids.last,
        current: HashMap::new(),
        actions: HashMap::new(),
    };
    let mut siblings = Siblings::new();
    let children = menus
        .into_iter()
        .map(|menu| walk.menu(menu, &[], &mut siblings))
        .collect();
    let (last, current, actions) = (walk.last, walk.current, walk.actions);
    ids.last = last;
    ids.by_key = current;
    let root = Node {
        id: 0,
        kind: Kind::Submenu,
        label: String::new(),
        enabled: true,
        toggle: None,
        children,
    };
    (root, actions)
}

/// The node with `id`, anywhere under (and including) `root`.
pub fn find(root: &Node, id: i32) -> Option<&Node> {
    if root.id == id {
        return Some(root);
    }
    root.children.iter().find_map(|child| find(child, id))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    gpui::actions!(global_menu_layout_test, [A, B, C, D, E]);

    /// Dilla=1 (Your instances=2, separator=3, Status=4, Start at login=5), Window=6 (Minimize=7, More=8 (Deep=9)).
    pub(crate) fn sample() -> Vec<Menu> {
        vec![
            Menu::new("Dilla").items([
                MenuItem::action("Your instances…", A),
                MenuItem::separator(),
                MenuItem::action("Status", B).disabled(true),
                MenuItem::action("Start_at login", C).checked(true),
            ]),
            Menu::new("Window").items([
                MenuItem::action("Minimize", D),
                MenuItem::submenu(Menu::new("More").items([MenuItem::action("Deep", E)])),
            ]),
        ]
    }

    fn ids(node: &Node, out: &mut Vec<i32>) {
        out.push(node.id);
        for child in &node.children {
            ids(child, out);
        }
    }

    #[test]
    fn ids_are_depth_first_from_one() {
        let (root, _) = build(sample(), &mut Ids::default());
        assert_eq!(root.id, 0);
        let mut all = Vec::new();
        ids(&root, &mut all);
        assert_eq!(all, (0..=9).collect::<Vec<_>>());
        assert_eq!(root.children[0].id, 1);
        assert_eq!(root.children[1].id, 6);
        assert_eq!(find(&root, 9).map(|n| n.label.as_str()), Some("Deep"));
        assert!(find(&root, 10).is_none());
    }

    #[test]
    fn labels_enabled_and_toggles() {
        let (root, _) = build(sample(), &mut Ids::default());
        let dilla = &root.children[0];
        let status = &dilla.children[2];
        assert_eq!(status.label, "Status");
        assert!(!status.enabled);
        assert_eq!(status.toggle, None);
        let start = &dilla.children[3];
        assert_eq!(start.label, "Start__at login");
        assert_eq!(start.toggle, Some(true));
        assert!(start.enabled);
        assert_eq!(dilla.children[0].toggle, None);
    }

    #[test]
    fn separators_and_submenus_keep_their_shape() {
        let (root, _) = build(sample(), &mut Ids::default());
        let sep = &root.children[0].children[1];
        assert_eq!(sep.kind, Kind::Separator);
        assert!(sep.label.is_empty());
        let more = &root.children[1].children[1];
        assert_eq!(more.kind, Kind::Submenu);
        assert_eq!(more.children.len(), 1);
        assert_eq!(more.children[0].label, "Deep");
    }

    #[test]
    fn an_id_maps_to_its_action() {
        let (root, actions) = build(sample(), &mut Ids::default());
        let start = root.children[0].children[3].id;
        assert!(actions[&start].partial_eq(&C));
        let sep = root.children[0].children[1].id;
        assert!(!actions.contains_key(&sep));
        assert!(!actions.contains_key(&root.children[1].children[1].id));
        assert!(!actions.contains_key(&0));
        assert_eq!(actions.len(), 5);
    }

    #[gpui::test]
    fn the_real_menu_bar_builds(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            crate::native::tray::install_sections(cx);
            let (root, actions) = build(crate::native::menus::menus(cx), &mut Ids::default());
            let top: Vec<_> = root.children.iter().map(|n| n.label.as_str()).collect();
            assert_eq!(top, ["Dilla", "Edit", "View", "Window"]);
            let edit = &root.children[1];
            let copy = edit.children.iter().find(|n| n.label == "Copy").unwrap();
            assert!(copy.enabled);
            assert!(actions.contains_key(&copy.id));
        });
    }

    #[test]
    fn a_rebuild_keeps_the_ids_of_unchanged_rows() {
        let mut ids = Ids::default();
        let (first, _) = build(sample(), &mut ids);
        // A row is inserted before the others in the Dilla menu, one is added at the end of Window.
        let mut menus = sample();
        menus[0]
            .items
            .insert(0, MenuItem::action("Instance two", A));
        menus[1].items.push(MenuItem::action("Close", B));
        let (second, actions) = build(menus, &mut ids);
        let before = |label: &str| find_label(&first, label).unwrap().id;
        let after = |label: &str| find_label(&second, label).unwrap().id;
        for label in [
            "Dilla",
            "Your instances…",
            "Status",
            "Start__at login",
            "Window",
            "Minimize",
            "More",
            "Deep",
        ] {
            assert_eq!(before(label), after(label), "{label}");
        }
        // The two new rows are fresh: past every earlier id, and distinct.
        let (a, b) = (after("Instance two"), after("Close"));
        assert!(a > 9 && b > 9 && a != b);
        assert!(actions.contains_key(&a) && actions.contains_key(&b));
        // The separator keeps its id too.
        assert_eq!(
            first.children[0].children[1].id,
            second.children[0].children[2].id
        );
    }

    #[test]
    fn a_removed_rows_id_never_resolves_to_another_row() {
        let mut ids = Ids::default();
        let (first, _) = build(sample(), &mut ids);
        let status = find_label(&first, "Status").unwrap().id;
        let mut menus = sample();
        menus[0].items.remove(2);
        let (second, actions) = build(menus, &mut ids);
        assert!(find(&second, status).is_none());
        assert!(!actions.contains_key(&status));
        // A row that comes back under the same label is a new row, not the old id.
        let (third, _) = build(sample(), &mut ids);
        let back = find_label(&third, "Status").unwrap().id;
        assert!(back != status && back > 9);
    }

    fn find_label<'a>(node: &'a Node, label: &str) -> Option<&'a Node> {
        if node.label == label {
            return Some(node);
        }
        node.children.iter().find_map(|c| find_label(c, label))
    }
}
