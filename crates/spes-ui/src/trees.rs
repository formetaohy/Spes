use super::{ChangeOutcome, Ui, UiEvent, UiResources};
use crate::input::{Key, KeyInput, KeyState, NamedKey};
use crate::lists::ListAlignment;
use spes_data::{Path, Scope, Segment, TreeItemScope, Value, resolve_path, resolve_value};
use spes_document::{Binding, NodeId, TreeSpec};
use spes_geometry::Point;
use std::collections::{BTreeMap, HashMap, HashSet};

const RECYCLE_LIMIT: usize = 32;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TreeEntry {
    list_path: Path,
    index: usize,
    item_path: Path,
    depth: usize,
    position: usize,
    size: usize,
    has_children: bool,
    expanded: bool,
    parent: Option<usize>,
}

impl TreeEntry {
    fn scope(&self, token: u64, base: Option<&Scope>) -> Scope {
        Scope::tree_item(
            base.cloned(),
            TreeItemScope {
                token,
                list: self.list_path.clone(),
                index: self.index,
                depth: self.depth,
                size: self.size,
                has_children: self.has_children,
                expanded: self.expanded,
            },
        )
    }

    fn item_scope(&self, token: u64) -> TreeItemScope {
        TreeItemScope {
            token,
            list: self.list_path.clone(),
            index: self.index,
            depth: self.depth,
            size: self.size,
            has_children: self.has_children,
            expanded: self.expanded,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct TreeState {
    expanded: HashMap<String, bool>,
}

#[derive(Clone, Debug)]
pub(crate) struct TreeNodeMeta {
    pub list: NodeId,
    pub entry: usize,
    pub depth: usize,
    pub position: usize,
    pub size: usize,
    pub has_children: bool,
    pub expanded: bool,
    pub path_key: String,
    pub parent: Option<usize>,
}

pub(crate) struct TreeView {
    slots: BTreeMap<usize, NodeId>,
    entries: Vec<TreeEntry>,
    keys: Vec<Option<String>>,
    recycled: Vec<NodeId>,
    extent: f32,
}

impl TreeView {
    fn new() -> Self {
        Self {
            slots: BTreeMap::new(),
            entries: Vec::new(),
            keys: Vec::new(),
            recycled: Vec::new(),
            extent: 0.0,
        }
    }

    pub(crate) fn take_recycled(&mut self) -> Vec<NodeId> {
        std::mem::take(&mut self.recycled)
    }
}

fn append_path(prefix: &Path, rest: &Path) -> Path {
    let mut segments = prefix.segments().to_vec();
    segments.extend_from_slice(rest.segments());
    Path::from_segments(segments)
}

fn append_index(prefix: &Path, index: usize) -> Path {
    let mut segments = prefix.segments().to_vec();
    segments.push(Segment::Index(index));
    Path::from_segments(segments)
}

fn tree_field_value<'a>(value: &'a Value, field: &str) -> Option<&'a Value> {
    let mut current = value;
    for segment in field.split('.') {
        let Value::Table(table) = current else {
            return None;
        };
        current = table.get(segment)?;
    }
    Some(current)
}

struct TreeFlatten<'a> {
    ui: &'a Ui,
    list_id: NodeId,
    spec: &'a TreeSpec,
    template_binding: Option<&'a Binding>,
    base_scope: Option<&'a Scope>,
    entries: Vec<TreeEntry>,
}

impl TreeFlatten<'_> {
    fn descend(&mut self, list_path: &Path, depth: usize, parent: Option<usize>) {
        let children_field = Path::parse(self.spec.children());
        let token = self.list_id.as_u64();
        let mut descriptors = Vec::new();
        {
            let value = self.ui.store.expect(list_path);
            let Value::List(items) = value else {
                panic!("tree children at {list_path} are a list");
            };
            let size = items.len();
            for (index, item) in items.iter().enumerate() {
                let item_path = append_index(list_path, index);
                let (has_children, child_count) = match tree_field_value(item, self.spec.children())
                {
                    None => (false, 0),
                    Some(Value::List(children)) => (!children.is_empty(), children.len()),
                    Some(other) => panic!(
                        "tree children field {:?} is a list, found {other:?}",
                        self.spec.children()
                    ),
                };
                let placeholder = TreeEntry {
                    list_path: list_path.clone(),
                    index,
                    item_path: item_path.clone(),
                    depth,
                    position: index,
                    size,
                    has_children,
                    expanded: self.spec.default_expanded(),
                    parent,
                };
                let expanded = if has_children {
                    match self.template_binding {
                        Some(binding) => {
                            let scope = placeholder.scope(token, self.base_scope);
                            binding
                                .resolve_scoped(&self.ui.store, Some(&scope))
                                .as_bool()
                        }
                        None => self
                            .ui
                            .tree_states
                            .get(&self.list_id)
                            .and_then(|state| state.expanded.get(&item_path.to_string()).copied())
                            .unwrap_or(self.spec.default_expanded()),
                    }
                } else {
                    false
                };
                descriptors.push((placeholder, expanded, has_children, child_count));
            }
        }
        for (entry, expanded, has_children, child_count) in descriptors {
            let child_list_path = append_path(&entry.item_path, &children_field);
            let entry_index = self.entries.len();
            self.entries.push(TreeEntry { expanded, ..entry });
            if has_children && expanded && child_count > 0 {
                self.descend(&child_list_path, depth + 1, Some(entry_index));
            }
        }
    }
}

impl Ui {
    fn flatten_tree(&self, list_id: NodeId, source: &Path) -> Vec<TreeEntry> {
        let spec = self
            .document
            .node(list_id)
            .tree()
            .expect("node is a tree container")
            .clone();
        let base_scope = self.document.node(list_id).scope().cloned();
        let template_binding = self.document.node(list_id).list_expanded_binding().cloned();
        let mut flatten = TreeFlatten {
            ui: self,
            list_id,
            spec: &spec,
            template_binding: template_binding.as_ref(),
            base_scope: base_scope.as_ref(),
            entries: Vec::new(),
        };
        flatten.descend(source, 0, None);
        flatten.entries
    }

    fn tree_entry_keys(
        &self,
        list_id: NodeId,
        source: &Path,
        entries: &[TreeEntry],
        key_field: Option<&str>,
    ) -> Vec<Option<String>> {
        let Some(field) = key_field else {
            return vec![None; entries.len()];
        };
        let _ = source;
        let base_scope = self.document.node(list_id).scope();
        let path = Path::parse(&format!("item.{field}"));
        let token = list_id.as_u64();
        let mut seen = HashSet::new();
        entries
            .iter()
            .map(|entry| {
                let scope = entry.scope(token, base_scope);
                let value = resolve_value(&self.store, &path, Some(&scope));
                let key = value.display_text();
                assert!(
                    seen.insert(key.clone()),
                    "tree item keys are unique, found duplicate {key:?}"
                );
                Some(key)
            })
            .collect()
    }

    pub(crate) fn apply_tree_node_meta(
        &self,
        id: NodeId,
        resolved: &mut spes_document::ResolvedNode,
    ) {
        let Some(meta) = self.tree_nodes.get(&id) else {
            return;
        };
        resolved.level = Some(meta.depth as u32);
        resolved.position_in_set = Some(meta.position as u32);
        resolved.size_of_set = Some(meta.size as u32);
        resolved.expanded = if meta.has_children {
            Some(meta.expanded)
        } else {
            None
        };
    }

    fn register_tree_node_meta(
        &mut self,
        root: NodeId,
        list_id: NodeId,
        entry_index: usize,
        entry: &TreeEntry,
    ) {
        self.tree_nodes.insert(
            root,
            TreeNodeMeta {
                list: list_id,
                entry: entry_index,
                depth: entry.depth,
                position: entry.position,
                size: entry.size,
                has_children: entry.has_children,
                expanded: entry.expanded,
                path_key: entry.item_path.to_string(),
                parent: entry.parent,
            },
        );
    }

    pub(crate) fn sync_tree(
        &mut self,
        resources: &mut UiResources,
        list_id: NodeId,
    ) -> ChangeOutcome {
        let mut layout_changed = false;
        let mut scene_changed = false;
        let Some(source) = self.document.node(list_id).list_source().cloned() else {
            return ChangeOutcome {
                layout_changed,
                scene_changed,
            };
        };
        let base_scope = self.document.node(list_id).scope().cloned();
        let source = resolve_path(&source, base_scope.as_ref());
        let extent = self
            .document
            .node(list_id)
            .list_extent()
            .expect("a tree declares item_extent");
        let entries = self.flatten_tree(list_id, &source);
        let count = entries.len();
        let total = count as f32 * extent;
        let content = match self.document.list_content(list_id) {
            Some(content) => content,
            None => {
                let created = self.document.ensure_list_content(list_id, total);
                self.resolve_fresh(created);
                self.layout
                    .insert_node(&self.document, &self.resolved, created, list_id);
                layout_changed = true;
                scene_changed = true;
                created
            }
        };
        if self.document.set_list_layout(list_id, total, 0.0, 0.0) {
            let outcome = self.recompute_node(resources, content);
            layout_changed |= outcome.layout_changed;
            scene_changed |= outcome.scene_changed;
        }
        let Some(rect) = self.layout.rect(list_id).copied() else {
            self.dirty_lists.remove(&list_id);
            return ChangeOutcome {
                layout_changed,
                scene_changed,
            };
        };
        let Some(resolved) = self.resolved.get(&list_id).cloned() else {
            self.dirty_lists.remove(&list_id);
            return ChangeOutcome {
                layout_changed,
                scene_changed,
            };
        };
        let border = resolved.style.border_width;
        let padding_top = resolved.style.padding.top;
        let viewport_h = (rect.size.height - border.vertical()).max(0.0);
        let mut view = self.trees.remove(&list_id).unwrap_or_else(TreeView::new);
        let old_offset = self
            .scrolls
            .get(&list_id)
            .map_or(Point::ZERO, |state| state.offset);
        let old_entries = std::mem::take(&mut view.entries);
        let key_field = self.document.node(list_id).list_key().map(str::to_string);
        let keys = self.tree_entry_keys(list_id, &source, &entries, key_field.as_deref());
        let old_keys = std::mem::replace(&mut view.keys, keys);
        let keys_changed = view.keys != old_keys;
        let old_start = (old_offset.y - padding_top).max(0.0);
        let old_anchor = if old_entries.is_empty() || old_start >= old_entries.len() as f32 * extent
        {
            None
        } else {
            let index = ((old_start / extent).floor() as usize).min(old_entries.len() - 1);
            old_keys
                .get(index)
                .cloned()
                .flatten()
                .map(|key| (key, old_start - index as f32 * extent))
        };
        let mut offset = old_offset;
        let max_offset = (total + padding_top - viewport_h).max(0.0);
        offset.y = offset.y.clamp(0.0, max_offset);
        if keys_changed
            && let Some((key, intra)) = old_anchor
            && let Some(index) = view
                .keys
                .iter()
                .position(|slot| slot.as_deref() == Some(key.as_str()))
        {
            offset.y = (index as f32 * extent + intra).clamp(0.0, max_offset);
        }
        if self.apply_scroll_offset(list_id, offset) {
            scene_changed = true;
        }
        let start = (offset.y - padding_top).max(0.0);
        let end = start + viewport_h;
        let first = if count == 0 || start >= total {
            count
        } else {
            ((start / extent).floor() as usize).min(count)
        };
        let last = if first >= count || end >= total {
            count
        } else {
            ((end / extent).ceil() as usize).clamp(first, count)
        };
        let old_slots = std::mem::take(&mut view.slots);
        let mut slots: BTreeMap<usize, NodeId> = BTreeMap::new();
        let mut freed: Vec<NodeId>;
        if keys_changed && key_field.is_some() {
            let mut old_by_key: HashMap<String, NodeId> = old_slots
                .iter()
                .filter_map(|(index, root)| {
                    old_keys
                        .get(*index)
                        .cloned()
                        .flatten()
                        .map(|key| (key, *root))
                })
                .collect();
            for index in first..last {
                if let Some(Some(key)) = view.keys.get(index)
                    && let Some(root) = old_by_key.remove(key)
                {
                    slots.insert(index, root);
                }
            }
            let assigned: HashSet<NodeId> = slots.values().copied().collect();
            freed = old_slots
                .into_values()
                .filter(|root| !assigned.contains(root))
                .collect();
        } else {
            freed = Vec::new();
            for (index, root) in old_slots {
                if index >= first && index < last {
                    slots.insert(index, root);
                } else {
                    freed.push(root);
                }
            }
        }
        for (index, entry) in entries.iter().enumerate().take(last).skip(first) {
            let item = entry.item_scope(list_id.as_u64());
            let root = if let Some(root) = slots.get(&index).copied() {
                let changed_entry = keys_changed || old_entries.get(index) != Some(entry);
                if changed_entry {
                    let nodes = self.document.rebind_tree_item(list_id, root, &item);
                    self.register_tree_node_meta(root, list_id, index, entry);
                    for id in nodes {
                        let outcome = self.recompute_node(resources, id);
                        layout_changed |= outcome.layout_changed;
                        scene_changed |= outcome.scene_changed;
                    }
                } else {
                    self.register_tree_node_meta(root, list_id, index, entry);
                }
                root
            } else if let Some(root) = view.recycled.pop() {
                let nodes = self.document.attach_tree_item(list_id, root, &item);
                self.clear_subtree_state(&nodes);
                self.register_tree_node_meta(root, list_id, index, entry);
                for id in nodes {
                    self.resolve_fresh(id);
                    let parent = self
                        .document
                        .node(id)
                        .parent()
                        .expect("an attached tree node has a parent");
                    self.layout
                        .insert_node(&self.document, &self.resolved, id, parent);
                }
                layout_changed = true;
                scene_changed = true;
                root
            } else {
                let root = self.document.spawn_tree_item(list_id, &item);
                self.register_tree_node_meta(root, list_id, index, entry);
                let nodes = self.document.subtree(root);
                for id in nodes {
                    self.resolve_fresh(id);
                    let parent = self
                        .document
                        .node(id)
                        .parent()
                        .expect("a spawned tree node has a parent");
                    self.layout
                        .insert_node(&self.document, &self.resolved, id, parent);
                }
                layout_changed = true;
                scene_changed = true;
                root
            };
            slots.insert(index, root);
        }
        for root in freed {
            if view.recycled.len() < RECYCLE_LIMIT {
                self.teardown_nested_lists(root);
                let nodes = self.document.subtree(root);
                self.clear_subtree_state(&nodes);
                let nodes = self.document.detach_list_item(root);
                for id in &nodes {
                    self.forget_node(*id);
                }
                self.layout.remove_subtree(&self.document, content, &nodes);
                view.recycled.push(root);
            } else {
                let nodes = self.document.subtree(root);
                self.clear_subtree_state(&nodes);
                let nodes = self.document.remove_list_item(root);
                for id in &nodes {
                    self.forget_node(*id);
                }
                self.layout.remove_subtree(&self.document, content, &nodes);
            }
            layout_changed = true;
            scene_changed = true;
        }
        let ordered: Vec<NodeId> = slots.values().copied().collect();
        if self.document.node(content).children() != ordered.as_slice() {
            self.document.reorder_children(content, &ordered);
            self.layout.sync_children(&self.document, content);
            layout_changed = true;
            scene_changed = true;
        }
        view.slots = slots;
        view.entries = entries;
        view.extent = extent;
        self.trees.insert(list_id, view);
        self.dirty_lists.remove(&list_id);
        ChangeOutcome {
            layout_changed,
            scene_changed,
        }
    }

    pub(crate) fn tree_entry_count(&self, list_id: NodeId) -> usize {
        self.trees
            .get(&list_id)
            .map_or(0, |view| view.entries.len())
    }

    fn tree_entry_at(&self, list_id: NodeId, index: usize) -> &TreeNodeMeta {
        let node = self
            .trees
            .get(&list_id)
            .and_then(|view| view.slots.get(&index).copied())
            .unwrap_or_else(|| panic!("tree entry {index} is mounted"));
        self.tree_nodes
            .get(&node)
            .unwrap_or_else(|| panic!("tree entry {index} carries metadata"))
    }

    pub(crate) fn expand_tree_node_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        expanded: bool,
    ) -> Option<UiEvent> {
        let meta = self.tree_nodes.get(&id).cloned()?;
        if !meta.has_children || meta.expanded == expanded {
            return None;
        }
        let writes = matches!(
            self.document.node(id).expanded_binding(),
            Some(Binding::Path(_))
        );
        if writes {
            self.store.begin_transaction("Expand");
            let changed = self
                .document
                .node(id)
                .expanded_binding()
                .cloned()
                .is_some_and(|binding| {
                    if let Binding::Path(path) = binding {
                        let resolved = resolve_path(&path, self.document.node(id).scope());
                        self.store.set_exact(&resolved, Value::Bool(expanded))
                    } else {
                        false
                    }
                });
            if !changed {
                self.store.commit_transaction();
                return None;
            }
            self.update_with(resources);
            self.store.commit_transaction();
        } else {
            self.tree_states
                .entry(meta.list)
                .or_default()
                .expanded
                .insert(meta.path_key.clone(), expanded);
            self.dirty_lists.insert(meta.list);
            self.update_with(resources);
        }
        Some(UiEvent::ExpandChanged { node: id, expanded })
    }

    pub(crate) fn scroll_tree_item_with(
        &mut self,
        resources: &mut UiResources,
        list_id: NodeId,
        index: usize,
        alignment: ListAlignment,
    ) -> bool {
        self.update_with(resources);
        let Some(view) = self.trees.get(&list_id) else {
            return false;
        };
        let count = view.entries.len();
        let extent = view.extent;
        assert!(
            index < count,
            "the scroll target index {index} lies within the tree length {count}"
        );
        let Some(rect) = self.layout.rect(list_id).copied() else {
            return false;
        };
        let Some(resolved) = self.resolved.get(&list_id) else {
            return false;
        };
        let viewport = (rect.size.height - resolved.style.border_width.vertical()).max(0.0);
        let padding = resolved.style.padding.top;
        let total = count as f32 * extent;
        let max_offset = (total + padding - viewport).max(0.0);
        let current = self
            .scrolls
            .get(&list_id)
            .map_or(Point::ZERO, |state| state.offset);
        let current_start = (current.y - padding).max(0.0);
        let item_start = index as f32 * extent;
        let align = match alignment {
            ListAlignment::Nearest => {
                if item_start >= current_start && item_start + extent <= current_start + viewport {
                    return false;
                }
                if item_start < current_start {
                    ListAlignment::Start
                } else {
                    ListAlignment::End
                }
            }
            other => other,
        };
        let raw = match align {
            ListAlignment::Start => item_start,
            ListAlignment::End => item_start + extent - viewport,
            ListAlignment::Nearest => unreachable!("nearest alignment resolves to start or end"),
        };
        let target = Point::new(current.x, (padding + raw).clamp(0.0, max_offset));
        let Some(state) = self.scrolls.get_mut(&list_id) else {
            return false;
        };
        if !state.scroll_to(target) {
            return false;
        }
        let target = state.offset;
        self.layout.set_scroll_offset(list_id, target);
        self.dirty_lists.insert(list_id);
        self.settle_scroll(resources);
        true
    }

    fn tree_entry_node(
        &mut self,
        resources: &mut UiResources,
        list_id: NodeId,
        index: usize,
    ) -> Option<NodeId> {
        if let Some(node) = self
            .trees
            .get(&list_id)
            .and_then(|view| view.slots.get(&index).copied())
            .filter(|node| self.document.contains(*node))
        {
            return Some(node);
        }
        self.scroll_tree_item_with(resources, list_id, index, ListAlignment::Nearest);
        self.trees
            .get(&list_id)
            .and_then(|view| view.slots.get(&index).copied())
            .filter(|node| self.document.contains(*node))
    }

    fn focus_tree_entry(
        &mut self,
        resources: &mut UiResources,
        list_id: NodeId,
        index: usize,
    ) -> Option<UiEvent> {
        let node = self.tree_entry_node(resources, list_id, index)?;
        if self.focused != Some(node) {
            self.set_focus_with(resources, Some(node));
        }
        Some(UiEvent::FocusChanged(Some(node)))
    }

    pub(crate) fn virtual_tree_key_with(
        &mut self,
        resources: &mut UiResources,
        input: &KeyInput,
    ) -> Option<Option<UiEvent>> {
        if input.state != KeyState::Pressed {
            return None;
        }
        let focused = self.focused?;
        let meta = self.tree_nodes.get(&focused).cloned()?;
        let list = meta.list;
        let count = self.tree_entry_count(list);
        if count == 0 {
            return Some(None);
        }
        match input.key {
            Key::Named(NamedKey::ArrowUp) => {
                if meta.entry == 0 {
                    return Some(None);
                }
                Some(self.focus_tree_entry(resources, list, meta.entry - 1))
            }
            Key::Named(NamedKey::ArrowDown) => {
                if meta.entry + 1 >= count {
                    return Some(None);
                }
                Some(self.focus_tree_entry(resources, list, meta.entry + 1))
            }
            Key::Named(NamedKey::Home) => Some(self.focus_tree_entry(resources, list, 0)),
            Key::Named(NamedKey::End) => Some(self.focus_tree_entry(resources, list, count - 1)),
            Key::Named(NamedKey::ArrowRight) => {
                if !meta.has_children {
                    return Some(None);
                }
                if !meta.expanded {
                    return Some(self.expand_tree_node_with(resources, focused, true));
                }
                let next = meta.entry + 1;
                if next >= count {
                    return Some(None);
                }
                let child = self.tree_entry_at(list, next);
                if child.parent == Some(meta.entry) {
                    Some(self.focus_tree_entry(resources, list, next))
                } else {
                    Some(None)
                }
            }
            Key::Named(NamedKey::ArrowLeft) => {
                if meta.has_children && meta.expanded {
                    return Some(self.expand_tree_node_with(resources, focused, false));
                }
                let Some(parent) = meta.parent else {
                    return Some(None);
                };
                Some(self.focus_tree_entry(resources, list, parent))
            }
            _ => None,
        }
    }

    pub fn tree_scroll_to_item(&mut self, list: NodeId, index: usize, nearest: bool) -> bool {
        self.with_resources(|ui, resources| {
            ui.scroll_tree_item_with(
                resources,
                list,
                index,
                if nearest {
                    ListAlignment::Nearest
                } else {
                    ListAlignment::Start
                },
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::{Key, KeyInput, KeyState, NamedKey, SemanticAction, Ui, UiEvent};
    use spes_data::Path;
    use spes_geometry::{Point, Size};

    fn tree_document(expanded_binding: bool, default_expanded: bool) -> String {
        let mut roots = Vec::new();
        for root in 0..40 {
            let mut children = Vec::new();
            for child in 0..4 {
                if child == 0 {
                    children.push(format!(
                        "{{ id = {}, name = \"C{root}-{child}\", open = true, children = [{{ id = {}, name = \"G{root}-{child}\", open = false }}] }}",
                        100_000 + root * 100 + child,
                        900_000 + root * 10 + child
                    ));
                } else {
                    children.push(format!(
                        "{{ id = {}, name = \"C{root}-{child}\", open = false }}",
                        100_000 + root * 100 + child
                    ));
                }
            }
            roots.push(format!(
                "{{ id = {root}, name = \"R{root}\", open = {}, children = [{}] }}",
                if root % 2 == 0 { "true" } else { "false" },
                children.join(", ")
            ));
        }
        let expanded = if expanded_binding {
            "expanded = \"{item.open}\"\n"
        } else {
            ""
        };
        format!(
            r##"
[data]
nodes = [
    {}
]

[ui]
width = 320
height = 300

[[ui.children]]
name = "tree"
for_each = "nodes"
item_extent = 24
item_key = "id"
overflow = "scroll"
direction = "column"
width = 280
height = 140
background = "#101010"
tree = {{ children = "children", indent = 16, default_expanded = {default_expanded} }}

[[ui.children.children]]
background = "#202020"
{expanded}
[[ui.children.children.children]]
text = "{{item.name}}:{{depth}}:{{size}}"
"##,
            roots.join(",\n    ")
        )
    }

    fn item_node(ui: &Ui, _tree: spes_document::NodeId, depth: u32) -> spes_document::NodeId {
        ui.semantics()
            .nodes
            .into_iter()
            .find(|node| node.role == spes_document::Role::TreeItem && node.level == Some(depth))
            .and_then(|node| node.id.node())
            .expect("the tree item exists")
    }

    #[test]
    fn virtual_tree_virtualizes_indents_expands_and_navigates() {
        let mut ui = Ui::from_toml(&tree_document(false, true), Size::new(320.0, 300.0));
        let tree = ui.document().find("tree").unwrap();
        assert!(ui.document().preorder().len() < 40);
        let view = ui.trees.get(&tree).unwrap();
        assert!(view.entries.len() > 100);
        assert!(view.slots.len() <= 8);
        let root = item_node(&ui, tree, 0);
        let root_node = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.id.node() == Some(root))
            .expect("the root item resolves");
        assert_eq!(root_node.expanded, Some(true));
        assert_eq!(root_node.position_in_set, Some(0));
        assert_eq!(root_node.size_of_set, Some(40));
        let child = item_node(&ui, tree, 1);
        let child_node = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.id.node() == Some(child))
            .expect("the child item resolves");
        assert_eq!(child_node.position_in_set, Some(0));
        assert_eq!(child_node.size_of_set, Some(4));
        assert_eq!(child_node.expanded, Some(true));
        let root_text = ui.document().node(root).children()[0];
        let child_text = ui.document().node(child).children()[0];
        let root_x = ui.rect(root_text).unwrap().origin.x;
        let child_x = ui.rect(child_text).unwrap().origin.x;
        assert!((child_x - root_x - 16.0).abs() < 0.5);
        let grandchild = item_node(&ui, tree, 2);
        let grandchild_node = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.id.node() == Some(grandchild))
            .unwrap();
        assert_eq!(grandchild_node.expanded, None);
        let count = ui.tree_entry_count(tree);

        ui.set_focus(Some(root));
        let left = KeyInput::new(Key::Named(NamedKey::ArrowLeft), KeyState::Pressed);
        assert_eq!(
            ui.key(left),
            Some(UiEvent::ExpandChanged {
                node: root,
                expanded: false
            })
        );
        assert!(ui.tree_entry_count(tree) < count);
        assert_eq!(ui.document().node(root).scope().unwrap().index(), 0);
        let root_node = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.id.node() == Some(root))
            .unwrap();
        assert_eq!(root_node.expanded, Some(false));
        let right = KeyInput::new(Key::Named(NamedKey::ArrowRight), KeyState::Pressed);
        assert_eq!(
            ui.key(right.clone()),
            Some(UiEvent::ExpandChanged {
                node: root,
                expanded: true
            })
        );
        assert_eq!(ui.tree_entry_count(tree), count);
        let event = ui.key(right);
        assert!(matches!(event, Some(UiEvent::FocusChanged(Some(_)))));
        let focused = ui.focused().unwrap();
        let focused_meta = ui.tree_nodes.get(&focused).unwrap().clone();
        assert_eq!(focused_meta.depth, 1);
        assert_eq!(focused_meta.parent, Some(0));
        let left = KeyInput::new(Key::Named(NamedKey::ArrowLeft), KeyState::Pressed);
        let collapsed = ui.key(left.clone());
        assert!(matches!(
            collapsed,
            Some(UiEvent::ExpandChanged {
                node,
                expanded: false
            }) if node == focused
        ));
        ui.key(left);
        assert_eq!(ui.focused(), Some(root));

        let end = KeyInput::new(Key::Named(NamedKey::End), KeyState::Pressed);
        let event = ui.key(end);
        assert!(matches!(event, Some(UiEvent::FocusChanged(Some(_)))));
        let offset = ui.scroll_offset(tree).unwrap();
        assert!(offset.y > 500.0);
        assert!(ui.document().preorder().len() < 40);
        let focused = ui.focused().unwrap();
        let meta = ui.tree_nodes.get(&focused).unwrap();
        assert!(meta.entry + 1 == ui.tree_entry_count(tree));
        assert_eq!(meta.depth, 1);

        assert!(ui.scroll_to_item(tree, 200));
        let offset = ui.scroll_offset(tree).unwrap();
        assert!(offset.y > 1000.0);
        assert!(ui.document().preorder().len() < 40);
        let view = ui.trees.get(&tree).unwrap();
        assert!(view.slots.keys().next().copied().unwrap() >= 190);

        let root = item_node(&ui, tree, 0);
        ui.set_focus(Some(root));
        let collapse = ui.semantic_action(root, SemanticAction::Collapse);
        assert_eq!(
            collapse,
            Some(UiEvent::ExpandChanged {
                node: root,
                expanded: false
            })
        );
        let root = item_node(&ui, tree, 0);
        let expand = ui.semantic_action(root, SemanticAction::Expand);
        assert_eq!(
            expand,
            Some(UiEvent::ExpandChanged {
                node: root,
                expanded: true
            })
        );
    }

    #[test]
    fn virtual_tree_expanded_binding_and_default_collapse_work() {
        let mut ui = Ui::from_toml(&tree_document(true, false), Size::new(320.0, 300.0));
        let tree = ui.document().find("tree").unwrap();
        assert_eq!(ui.tree_entry_count(tree), 140);
        let first = item_node(&ui, tree, 0);
        let event = ui.semantic_action(first, SemanticAction::Collapse);
        assert_eq!(
            event,
            Some(UiEvent::ExpandChanged {
                node: first,
                expanded: false
            })
        );
        assert!(!ui.store().expect(&Path::parse("nodes.0.open")).as_bool());
        assert_eq!(ui.tree_entry_count(tree), 135);
        let collapsed = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| {
                node.role == spes_document::Role::TreeItem
                    && node.position_in_set == Some(1)
                    && node.level == Some(0)
            })
            .unwrap();
        assert_eq!(collapsed.expanded, Some(false));
        let first = item_node(&ui, tree, 0);
        let event = ui.semantic_action(first, SemanticAction::Expand);
        assert_eq!(
            event,
            Some(UiEvent::ExpandChanged {
                node: first,
                expanded: true
            })
        );
        assert!(ui.store().expect(&Path::parse("nodes.0.open")).as_bool());
        assert_eq!(ui.tree_entry_count(tree), 140);

        let default_doc = tree_document(false, false);
        let ui = Ui::from_toml(&default_doc, Size::new(320.0, 300.0));
        let tree = ui.document().find("tree").unwrap();
        assert_eq!(ui.tree_entry_count(tree), 40);

        let double_doc = tree_document(false, true);
        let mut ui = Ui::from_toml(&double_doc, Size::new(320.0, 300.0));
        let tree = ui.document().find("tree").unwrap();
        let before = ui.tree_entry_count(tree);
        let root = item_node(&ui, tree, 0);
        let rect = *ui.rect(root).unwrap();
        let point = Point::new(
            rect.origin.x + rect.size.width * 0.5,
            rect.origin.y + rect.size.height * 0.5,
        );
        ui.pointer_down(point);
        ui.pointer_up(point);
        ui.pointer_down(point);
        ui.pointer_up(point);
        assert!(ui.tree_entry_count(tree) < before);
    }
}
