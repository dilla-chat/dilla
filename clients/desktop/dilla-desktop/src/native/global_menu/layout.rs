//! The menu bar as a dbusmenu node tree plus an action table. Pure: no zbus, no `App`.

use std::collections::HashMap;

use gpui::{Action, Menu, MenuItem};

#[derive(Debug, Clone, PartialEq)]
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

/// dbusmenu reads `_` as the access-key marker: a literal one is doubled.
pub(crate) fn escape(label: &str) -> String {
    label.replace('_', "__")
}

struct Walk {
    next: i32,
    actions: HashMap<i32, Box<dyn Action>>,
}

impl Walk {
    fn id(&mut self) -> i32 {
        self.next += 1;
        self.next
    }

    fn menu(&mut self, menu: Menu) -> Node {
        let id = self.id();
        Node {
            id,
            kind: Kind::Submenu,
            label: escape(&menu.name),
            enabled: true,
            toggle: None,
            children: self.items(menu.items),
        }
    }

    fn items(&mut self, items: Vec<MenuItem>) -> Vec<Node> {
        let mut nodes = Vec::new();
        for item in items {
            match item {
                MenuItem::Separator => {
                    let id = self.id();
                    nodes.push(Node {
                        id,
                        kind: Kind::Separator,
                        label: String::new(),
                        enabled: true,
                        toggle: None,
                        children: Vec::new(),
                    });
                }
                MenuItem::Submenu(menu) => nodes.push(self.menu(menu)),
                MenuItem::SystemMenu(_) => {}
                MenuItem::Action {
                    name,
                    action,
                    checked,
                    disabled,
                    ..
                } => {
                    let id = self.id();
                    self.actions.insert(id, action);
                    nodes.push(Node {
                        id,
                        kind: Kind::Standard,
                        label: escape(&name),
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

/// The root (id 0, a submenu) whose children are the menu bar's menus, and the actions by node id. Ids run depth
/// first from 1. The macOS-only Services menu is skipped.
pub fn build(menus: Vec<Menu>) -> (Node, HashMap<i32, Box<dyn Action>>) {
    let mut walk = Walk {
        next: 0,
        actions: HashMap::new(),
    };
    let children = menus.into_iter().map(|menu| walk.menu(menu)).collect();
    let root = Node {
        id: 0,
        kind: Kind::Submenu,
        label: String::new(),
        enabled: true,
        toggle: None,
        children,
    };
    (root, walk.actions)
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
        let (root, _) = build(sample());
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
        let (root, _) = build(sample());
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
        let (root, _) = build(sample());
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
        let (root, actions) = build(sample());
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
            let (root, actions) = build(crate::native::menus::menus(cx));
            let top: Vec<_> = root.children.iter().map(|n| n.label.as_str()).collect();
            assert_eq!(top, ["Dilla", "Edit", "View", "Window"]);
            let edit = &root.children[1];
            let copy = edit.children.iter().find(|n| n.label == "Copy").unwrap();
            assert!(copy.enabled);
            assert!(actions.contains_key(&copy.id));
        });
    }
}
