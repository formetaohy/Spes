use crate::node::{Binding, Node, NodeId, NodeKind};
use crate::style::{StateStyles, Style};
use slotmap::SlotMap;
use spes_data::Template;
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub enum DocumentChange {
    Added {
        parent: NodeId,
        id: NodeId,
    },
    Removed {
        parent: NodeId,
        id: NodeId,
        subtree: Vec<NodeId>,
    },
    NodeChanged(NodeId),
}

pub struct Document {
    nodes: SlotMap<NodeId, Node>,
    names: HashMap<String, NodeId>,
    root: NodeId,
    revision: u64,
    changes: Vec<DocumentChange>,
}

impl Document {
    pub fn new(root: Node) -> Self {
        let mut nodes: SlotMap<NodeId, Node> = SlotMap::with_key();
        let root_id = nodes.insert(root);
        let mut document = Self {
            nodes,
            names: HashMap::new(),
            root: root_id,
            revision: 0,
            changes: Vec::new(),
        };
        document.register_name(root_id);
        document
    }

    pub fn root(&self) -> NodeId {
        self.root
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn contains(&self, id: NodeId) -> bool {
        self.nodes.contains_key(id)
    }

    pub fn node(&self, id: NodeId) -> &Node {
        self.nodes
            .get(id)
            .unwrap_or_else(|| panic!("node {id:?} is not part of the document"))
    }

    pub fn find(&self, name: &str) -> Option<NodeId> {
        self.names.get(name).copied()
    }

    pub fn add_node(&mut self, parent: NodeId, node: Node) -> NodeId {
        self.node(parent);
        let id = self.nodes.insert(node);
        self.nodes[parent].push_child(id);
        self.nodes[id].attach(parent);
        self.register_name(id);
        self.revision += 1;
        self.changes.push(DocumentChange::Added { parent, id });
        id
    }

    pub fn remove_node(&mut self, id: NodeId) {
        assert!(id != self.root, "the root node cannot be removed");
        let parent = self
            .node(id)
            .parent()
            .expect("a non-root node has a parent");
        self.nodes[parent].remove_child(id);
        let mut subtree = Vec::new();
        collect_subtree(&self.nodes, id, &mut subtree);
        self.remove_subtree(id);
        self.revision += 1;
        self.changes.push(DocumentChange::Removed {
            parent,
            id,
            subtree,
        });
    }

    pub fn set_style(&mut self, id: NodeId, style: Style) {
        self.node(id);
        self.nodes[id].set_style(style);
        self.changed(id);
    }

    pub fn set_states(&mut self, id: NodeId, states: StateStyles) {
        self.node(id);
        self.nodes[id].set_states(states);
        self.changed(id);
    }

    pub fn set_text(&mut self, id: NodeId, text: Template) {
        self.node(id);
        self.nodes[id].set_text(text);
        self.changed(id);
    }

    pub fn set_label(&mut self, id: NodeId, label: Option<Template>) {
        self.node(id);
        self.nodes[id].set_label(label);
        self.changed(id);
    }

    pub fn set_visible(&mut self, id: NodeId, visible: Binding) {
        self.node(id);
        self.nodes[id].set_visible(visible);
        self.changed(id);
    }

    pub fn set_disabled(&mut self, id: NodeId, disabled: Binding) {
        self.node(id);
        self.nodes[id].set_disabled(disabled);
        self.changed(id);
    }

    pub fn take_changes(&mut self) -> Vec<DocumentChange> {
        std::mem::take(&mut self.changes)
    }

    fn changed(&mut self, id: NodeId) {
        self.revision += 1;
        self.changes.push(DocumentChange::NodeChanged(id));
    }

    pub fn preorder(&self) -> Vec<NodeId> {
        let mut order = Vec::new();
        self.collect(self.root, &mut order);
        order
    }

    fn collect(&self, id: NodeId, order: &mut Vec<NodeId>) {
        order.push(id);
        for child in self.node(id).children() {
            self.collect(*child, order);
        }
    }

    fn register_name(&mut self, id: NodeId) {
        let name = self.node(id).name().map(str::to_string);
        if let Some(name) = name {
            let previous = self.names.insert(name.clone(), id);
            assert!(
                previous.is_none(),
                "the node name {name:?} is used more than once"
            );
        }
    }

    fn remove_subtree(&mut self, id: NodeId) {
        let children = self.node(id).children().to_vec();
        for child in children {
            self.remove_subtree(child);
        }
        let name = self.node(id).name().map(str::to_string);
        if let Some(name) = name {
            self.names.remove(&name);
        }
        self.nodes.remove(id);
    }
}

fn collect_subtree(nodes: &SlotMap<NodeId, Node>, id: NodeId, order: &mut Vec<NodeId>) {
    order.push(id);
    for child in nodes[id].children() {
        collect_subtree(nodes, *child, order);
    }
}

impl Document {
    pub fn kind_of(&self, id: NodeId) -> NodeKind {
        self.node(id).kind()
    }

    pub fn resolve(&self, store: &spes_data::Store) -> HashMap<NodeId, crate::node::ResolvedNode> {
        self.preorder()
            .into_iter()
            .map(|id| (id, self.node(id).resolve(store)))
            .collect()
    }
}
