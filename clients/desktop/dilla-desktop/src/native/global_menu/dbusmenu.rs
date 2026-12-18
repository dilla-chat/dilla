//! The `com.canonical.dbusmenu` interface (version 3) over a shared snapshot of the layout.
//!
//! zbus runs these methods on its own executor thread, so they never touch `App`: they read the snapshot (plain data)
//! and send an [`Activation`] over a channel that the UI thread drains. Nothing here logs.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::UnboundedSender;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{Array, Dict, OwnedValue, StructureBuilder, Type, Value};

use super::layout::{Kind, Node, find};

/// The current layout and its revision (it goes up whenever the tree differs).
pub struct Snapshot {
    pub revision: u32,
    pub root: Node,
}

/// A row the user clicked: which window's path it came in on, the node id, and the layout revision the id was
/// checked against.
///
/// Obligation on the consumer (the pump on the UI thread): drop an activation whose `revision` is not the current
/// one, even though ids are stable across rebuilds, because the row may have changed meaning or gone since.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Activation {
    pub slot: u32,
    pub id: i32,
    pub revision: u32,
}

/// One interface instance, served at one window's path.
pub struct DbusMenu {
    pub snapshot: Arc<Mutex<Snapshot>>,
    pub slot: u32,
    pub events: UnboundedSender<Activation>,
}

/// `(ia{sv}av)`: the children are variants holding a structure of the same shape.
#[derive(Debug, Serialize, Deserialize, Type)]
pub struct LayoutItem {
    pub id: i32,
    pub props: HashMap<String, OwnedValue>,
    pub children: Vec<OwnedValue>,
}

fn owned<'a>(value: impl Into<Value<'a>>) -> OwnedValue {
    // Only a file descriptor cannot be owned; none is ever passed here.
    OwnedValue::try_from(value.into()).unwrap_or_else(|_| {
        debug_assert!(false, "a plain value always becomes an owned value");
        OwnedValue::from(false)
    })
}

/// The node's properties, limited to `names` when that is not empty.
pub fn properties(node: &Node, names: &[String]) -> HashMap<String, OwnedValue> {
    let wanted = |name: &str| names.is_empty() || names.iter().any(|n| n == name);
    let mut props = HashMap::new();
    let mut put = |name: &str, value: OwnedValue| {
        if wanted(name) {
            props.insert(name.to_owned(), value);
        }
    };
    match node.kind {
        Kind::Separator => put("type", owned("separator")),
        Kind::Standard | Kind::Submenu => put("label", owned(node.label.as_str())),
    }
    put("enabled", owned(node.enabled));
    put("visible", owned(true));
    if let Some(checked) = node.toggle {
        put("toggle-type", owned("checkmark"));
        put("toggle-state", owned(i32::from(checked)));
    }
    if node.kind == Kind::Submenu {
        put("children-display", owned("submenu"));
    }
    props
}

fn structure(item: LayoutItem) -> OwnedValue {
    let props = Dict::from(item.props);
    let children = Array::from(item.children);
    let built = StructureBuilder::new()
        .add_field(item.id)
        .append_field(Value::Dict(props))
        .append_field(Value::Array(children))
        .build();
    match built {
        Ok(s) => owned(Value::Structure(s)),
        Err(_) => {
            debug_assert!(false, "the layout structure is well formed");
            owned(false)
        }
    }
}

/// `node` and, while `depth` allows, its descendants. `depth` -1 is the whole subtree, 0 the node alone.
pub fn layout_item(node: &Node, depth: i32, names: &[String]) -> LayoutItem {
    let children = if depth == 0 {
        Vec::new()
    } else {
        node.children
            .iter()
            .map(|child| structure(layout_item(child, depth - 1, names)))
            .collect()
    };
    LayoutItem {
        id: node.id,
        props: properties(node, names),
        children,
    }
}

impl DbusMenu {
    fn snapshot(&self) -> std::sync::MutexGuard<'_, Snapshot> {
        self.snapshot.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Sends the activation when `id` is an enabled row.
    fn click(&self, id: i32) -> bool {
        // The revision is read under the same lock as the id check, so the pair is one consistent view.
        let revision = {
            let snapshot = self.snapshot();
            find(&snapshot.root, id)
                .is_some_and(|n| n.kind == Kind::Standard && n.enabled)
                .then_some(snapshot.revision)
        };
        if let Some(revision) = revision {
            let _ = self.events.send(Activation {
                slot: self.slot,
                id,
                revision,
            });
        }
        revision.is_some()
    }
}

#[zbus::interface(name = "com.canonical.dbusmenu")]
impl DbusMenu {
    fn get_layout(
        &self,
        parent_id: i32,
        recursion_depth: i32,
        property_names: Vec<String>,
    ) -> zbus::fdo::Result<(u32, LayoutItem)> {
        let snapshot = self.snapshot();
        let node = find(&snapshot.root, parent_id)
            .ok_or_else(|| zbus::fdo::Error::InvalidArgs("no such menu item".to_owned()))?;
        Ok((
            snapshot.revision,
            layout_item(node, recursion_depth, &property_names),
        ))
    }

    fn get_group_properties(
        &self,
        ids: Vec<i32>,
        property_names: Vec<String>,
    ) -> Vec<(i32, HashMap<String, OwnedValue>)> {
        let snapshot = self.snapshot();
        let mut out = Vec::new();
        if ids.is_empty() {
            collect(&snapshot.root, &property_names, &mut out);
        } else {
            for id in ids {
                if let Some(node) = find(&snapshot.root, id) {
                    out.push((id, properties(node, &property_names)));
                }
            }
        }
        out
    }

    fn get_property(&self, id: i32, name: String) -> zbus::fdo::Result<OwnedValue> {
        let snapshot = self.snapshot();
        let node = find(&snapshot.root, id)
            .ok_or_else(|| zbus::fdo::Error::InvalidArgs("no such menu item".to_owned()))?;
        properties(node, std::slice::from_ref(&name))
            .remove(&name)
            .ok_or_else(|| zbus::fdo::Error::InvalidArgs("no such property".to_owned()))
    }

    fn event(&self, id: i32, event_id: String, _data: OwnedValue, _timestamp: u32) {
        if event_id == "clicked" {
            self.click(id);
        }
    }

    /// The ids that are not in the menu.
    fn event_group(&self, events: Vec<(i32, String, OwnedValue, u32)>) -> Vec<i32> {
        let mut unknown = Vec::new();
        for (id, event_id, _, _) in events {
            let known = find(&self.snapshot().root, id).is_some();
            if !known {
                unknown.push(id);
            } else if event_id == "clicked" {
                self.click(id);
            }
        }
        unknown
    }

    /// The layout never changes under the user's hand: nothing to refresh.
    fn about_to_show(&self, _id: i32) -> bool {
        false
    }

    fn about_to_show_group(&self, _ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        (Vec::new(), Vec::new())
    }

    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }

    #[zbus(property)]
    fn text_direction(&self) -> String {
        "ltr".to_owned()
    }

    #[zbus(property)]
    fn status(&self) -> String {
        "normal".to_owned()
    }

    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }

    #[zbus(signal)]
    pub async fn layout_updated(
        emitter: &SignalEmitter<'_>,
        revision: u32,
        parent: i32,
    ) -> zbus::Result<()>;
}

fn collect(node: &Node, names: &[String], out: &mut Vec<(i32, HashMap<String, OwnedValue>)>) {
    out.push((node.id, properties(node, names)));
    for child in &node.children {
        collect(child, names, out);
    }
}

#[cfg(test)]
mod tests {
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    use super::super::layout::{Ids, build, tests::sample};
    use super::*;

    fn menu() -> (DbusMenu, UnboundedReceiver<Activation>) {
        let (root, _) = build(sample(), &mut Ids::default());
        let (events, rx) = unbounded_channel();
        let menu = DbusMenu {
            snapshot: Arc::new(Mutex::new(Snapshot { revision: 7, root })),
            slot: 4,
            events,
        };
        (menu, rx)
    }

    fn count(item: &LayoutItem) -> usize {
        1 + item
            .children
            .iter()
            .map(|c| count(&layout_of(c)))
            .sum::<usize>()
    }

    /// Reads a child variant back into a `LayoutItem`.
    fn layout_of(value: &OwnedValue) -> LayoutItem {
        let inner: Value = value.try_clone().unwrap().into();
        let (id, props, children): (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>) =
            inner.try_into().unwrap();
        LayoutItem {
            id,
            props,
            children,
        }
    }

    #[test]
    fn get_layout_whole_tree_and_depth_limits() {
        let (menu, _rx) = menu();
        let (rev, all) = menu.get_layout(0, -1, vec![]).unwrap();
        assert_eq!(rev, 7);
        assert_eq!(all.id, 0);
        assert_eq!(count(&all), 10);

        let (_, shallow) = menu.get_layout(0, 1, vec![]).unwrap();
        assert_eq!(shallow.children.len(), 2);
        assert!(layout_of(&shallow.children[0]).children.is_empty());
        assert_eq!(layout_of(&shallow.children[1]).id, 6);

        let (_, only) = menu.get_layout(0, 0, vec![]).unwrap();
        assert!(only.children.is_empty());

        let (_, sub) = menu.get_layout(6, -1, vec![]).unwrap();
        assert_eq!(sub.id, 6);
        assert_eq!(count(&sub), 4);

        assert!(matches!(
            menu.get_layout(99, -1, vec![]),
            Err(zbus::fdo::Error::InvalidArgs(_))
        ));
    }

    #[test]
    fn property_filter() {
        let (menu, _rx) = menu();
        let (_, item) = menu.get_layout(5, 0, vec!["label".into()]).unwrap();
        assert_eq!(item.props.keys().collect::<Vec<_>>(), ["label"]);

        let (_, toggle) = menu.get_layout(5, 0, vec![]).unwrap();
        assert!(toggle.props.contains_key("toggle-type"));
        assert!(toggle.props.contains_key("toggle-state"));
        assert!(!toggle.props.contains_key("children-display"));
        assert_eq!(
            toggle.props["toggle-state"].downcast_ref::<i32>().unwrap(),
            1
        );

        let (_, plain) = menu.get_layout(2, 0, vec![]).unwrap();
        assert!(!plain.props.contains_key("toggle-type"));
        assert!(!plain.props.contains_key("toggle-state"));
        assert!(!plain.props.contains_key("children-display"));

        let (_, sub) = menu.get_layout(1, 0, vec![]).unwrap();
        assert_eq!(
            sub.props["children-display"]
                .downcast_ref::<&str>()
                .unwrap(),
            "submenu"
        );

        let (_, sep) = menu.get_layout(3, 0, vec![]).unwrap();
        assert_eq!(
            sep.props["type"].downcast_ref::<&str>().unwrap(),
            "separator"
        );
        assert!(!sep.props.contains_key("label"));

        let (_, disabled) = menu.get_layout(4, 0, vec![]).unwrap();
        assert!(!disabled.props["enabled"].downcast_ref::<bool>().unwrap());

        let group = menu.get_group_properties(vec![5, 99], vec!["label".into()]);
        assert_eq!(group.len(), 1);
        assert_eq!(group[0].0, 5);
        assert!(menu.get_property(5, "label".into()).is_ok());
        assert!(menu.get_property(5, "nope".into()).is_err());
    }

    #[test]
    fn clicked_sends_an_activation() {
        let (menu, mut rx) = menu();
        let data = owned(0i32);
        menu.event(2, "clicked".into(), data.try_clone().unwrap(), 0);
        assert_eq!(
            rx.try_recv().unwrap(),
            Activation {
                slot: 4,
                id: 2,
                revision: 7
            }
        );

        menu.event(2, "hovered".into(), data.try_clone().unwrap(), 0);
        menu.event(3, "clicked".into(), data.try_clone().unwrap(), 0); // separator
        menu.event(4, "clicked".into(), data.try_clone().unwrap(), 0); // disabled
        menu.event(1, "clicked".into(), data.try_clone().unwrap(), 0); // submenu
        menu.event(99, "clicked".into(), data.try_clone().unwrap(), 0); // unknown
        assert!(rx.try_recv().is_err());

        let unknown = menu.event_group(vec![
            (5, "clicked".into(), data.try_clone().unwrap(), 0),
            (99, "clicked".into(), data.try_clone().unwrap(), 0),
        ]);
        assert_eq!(unknown, [99]);
        assert_eq!(
            rx.try_recv().unwrap(),
            Activation {
                slot: 4,
                id: 5,
                revision: 7
            }
        );
        assert!(rx.try_recv().is_err());
        assert!(!menu.about_to_show(1));
    }

    #[test]
    fn the_reply_survives_the_wire() {
        use zbus::zvariant::{Endian, serialized::Context, to_bytes};

        let (menu, _rx) = menu();
        let reply = menu.get_layout(0, -1, vec![]).unwrap();

        // Two out-arguments: the message body is `u(ia{sv}av)`, not one wrapping struct.
        let call = zbus::message::Message::method_call("/MenuBar/1", "GetLayout")
            .unwrap()
            .build(&())
            .unwrap();
        let message = zbus::message::Message::method_return(&call.header())
            .unwrap()
            .build(&reply)
            .unwrap();
        // zbus keeps the body as one tuple in memory (`(u(...))`), but the wire's SIGNATURE header field drops the outer
        // parentheses: the length byte 11, then `u(ia{sv}av)`.
        let raw: &[u8] = message.data();
        let wire = b"\x0bu(ia{sv}av)\0";
        assert!(raw.windows(wire.len()).any(|w| w == wire));
        let nested = b"(u(ia{sv}av))";
        assert!(!raw.windows(nested.len()).any(|w| w == nested));

        let ctx = Context::new_dbus(Endian::Little, 0);
        let bytes = to_bytes(ctx, &reply).unwrap();
        let (back, _): ((u32, LayoutItem), usize) = bytes.deserialize().unwrap();
        assert_eq!(back.0, 7);
        let root = back.1;
        assert_eq!(root.id, 0);
        assert_eq!(count(&root), 10);
        // Dilla -> "Start__at login" (id 5): the toggle properties arrive typed.
        let dilla = layout_of(&root.children[0]);
        let start = layout_of(&dilla.children[3]);
        assert_eq!(start.id, 5);
        assert_eq!(
            start.props["toggle-type"].downcast_ref::<&str>().unwrap(),
            "checkmark"
        );
        assert_eq!(
            start.props["toggle-state"].downcast_ref::<i32>().unwrap(),
            1
        );
        assert_eq!(
            start.props["label"].downcast_ref::<&str>().unwrap(),
            "Start__at login"
        );
        assert_eq!(
            dilla.props["children-display"]
                .downcast_ref::<&str>()
                .unwrap(),
            "submenu"
        );
        // The nested submenu (More, id 8) keeps its child.
        let window = layout_of(&root.children[1]);
        let more = layout_of(&window.children[1]);
        assert_eq!(more.id, 8);
        assert_eq!(layout_of(&more.children[0]).id, 9);
    }

    #[test]
    fn layout_item_signature() {
        assert_eq!(<LayoutItem as Type>::SIGNATURE.to_string(), "(ia{sv}av)");
        assert_eq!(
            <(u32, LayoutItem) as Type>::SIGNATURE.to_string(),
            "(u(ia{sv}av))"
        );
    }
}
