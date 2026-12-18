use super::{ChangeOutcome, Ui};
use spes_data::resolve_path;
use spes_document::{Direction, NodeId};
use spes_geometry::{Edges, Point, Rect};
use std::collections::BTreeMap;

pub(crate) struct ListView {
    slots: BTreeMap<usize, NodeId>,
    direction: Option<Direction>,
}

impl ListView {
    fn new() -> Self {
        Self {
            slots: BTreeMap::new(),
            direction: None,
        }
    }
}

impl Ui {
    pub(crate) fn initialize_lists(&mut self) {
        let list_ids: Vec<NodeId> = self
            .document
            .preorder()
            .into_iter()
            .filter(|id| self.document.node(*id).list_source().is_some())
            .collect();
        for list_id in list_ids {
            let source = self
                .document
                .node(list_id)
                .list_source()
                .expect("the node is a list")
                .clone();
            let scope = self.document.node(list_id).scope().cloned();
            let source = resolve_path(&source, scope.as_ref());
            let extent = self
                .document
                .node(list_id)
                .list_extent()
                .expect("the list has an extent");
            let count = self.store.expect(&source).as_list().len();
            self.document
                .ensure_list_content(list_id, count as f32 * extent);
        }
        self.lists.clear();
        self.document.take_changes();
    }

    pub(crate) fn sync_lists(&mut self) -> ChangeOutcome {
        let list_ids: Vec<NodeId> = self
            .document
            .preorder()
            .into_iter()
            .filter(|id| self.document.node(*id).list_source().is_some())
            .collect();
        self.lists.retain(|id, _| {
            self.document.contains(*id) && self.document.node(*id).list_source().is_some()
        });
        let mut layout_changed = false;
        let mut scene_changed = false;
        for list_id in list_ids {
            let Some(source) = self.document.node(list_id).list_source().cloned() else {
                continue;
            };
            let scope = self.document.node(list_id).scope().cloned();
            let source = resolve_path(&source, scope.as_ref());
            let extent = self
                .document
                .node(list_id)
                .list_extent()
                .expect("the list has an extent");
            let count = self.store.expect(&source).as_list().len();
            let total = count as f32 * extent;

            let mut content = self.document.list_content(list_id);
            if content.is_none() {
                let created = self.document.ensure_list_content(list_id, total);
                self.resolve_fresh(created);
                self.layout
                    .insert_node(&self.document, &self.resolved, created, list_id);
                content = Some(created);
                layout_changed = true;
                scene_changed = true;
            }
            let content = content.expect("the list content exists");
            self.lists.entry(list_id).or_insert_with(ListView::new);

            let Some(rect) = self.layout.rect(list_id).copied() else {
                continue;
            };
            let Some(resolved) = self.resolved.get(&list_id) else {
                continue;
            };
            let direction = resolved.style.direction;
            let border = resolved.style.border_width;
            let padding = resolved.style.padding;
            let offset = self
                .scrolls
                .get(&list_id)
                .map_or(Point::ZERO, |state| state.offset);
            let (first, last) =
                visible_range(direction, rect, border, padding, offset, extent, count);

            if self
                .document
                .set_list_layout(list_id, total, first, last, count, extent)
            {
                let outcome = self.recompute_node(content);
                layout_changed |= outcome.layout_changed;
                scene_changed |= outcome.scene_changed;
            }

            let mut view = self.lists.remove(&list_id).expect("the list view exists");
            if view.direction != Some(direction) {
                let existing: Vec<(usize, NodeId)> = view
                    .slots
                    .iter()
                    .map(|(index, root)| (*index, *root))
                    .collect();
                for (index, root) in existing {
                    let nodes = self.document.rebind_list_item(list_id, root, index);
                    for node in &nodes {
                        let outcome = self.recompute_node(*node);
                        layout_changed |= outcome.layout_changed;
                        scene_changed |= outcome.scene_changed;
                    }
                }
                view.direction = Some(direction);
            }
            let stale: Vec<usize> = view
                .slots
                .keys()
                .copied()
                .filter(|index| *index < first || *index >= last)
                .collect();
            let mut recycled = Vec::new();
            for index in stale {
                if let Some(root) = view.slots.remove(&index) {
                    recycled.push(root);
                }
            }
            for index in first..last {
                if view.slots.contains_key(&index) {
                    continue;
                }
                let root = if let Some(root) = recycled.pop() {
                    let nodes = self.document.rebind_list_item(list_id, root, index);
                    self.clear_subtree_state(&nodes);
                    for node in &nodes {
                        let outcome = self.recompute_node(*node);
                        layout_changed |= outcome.layout_changed;
                        scene_changed |= outcome.scene_changed;
                    }
                    root
                } else {
                    let root = self.document.spawn_list_item(list_id, index);
                    let nodes = self.document.subtree(root);
                    for node in &nodes {
                        self.resolve_fresh(*node);
                        let parent = self
                            .document
                            .node(*node)
                            .parent()
                            .expect("a spawned list node has a parent");
                        self.layout
                            .insert_node(&self.document, &self.resolved, *node, parent);
                    }
                    layout_changed = true;
                    scene_changed = true;
                    root
                };
                view.slots.insert(index, root);
            }
            for root in recycled {
                let nodes = self.document.remove_list_item(root);
                self.clear_subtree_state(&nodes);
                for id in &nodes {
                    self.resolved.remove(id);
                    self.dependencies.remove(*id);
                    self.list_sources.remove(id);
                }
                self.layout.remove_subtree(&self.document, content, &nodes);
                layout_changed = true;
                scene_changed = true;
            }
            let ordered: Vec<NodeId> = view.slots.values().copied().collect();
            if self.document.node(content).children() != ordered {
                self.document.reorder_children(content, &ordered);
                self.layout.sync_children(&self.document, content);
                layout_changed = true;
                scene_changed = true;
            }
            self.lists.insert(list_id, view);
        }
        ChangeOutcome {
            layout_changed,
            scene_changed,
        }
    }

    fn clear_subtree_state(&mut self, nodes: &[NodeId]) {
        let mut focus_cleared = false;
        for id in nodes {
            self.animations.remove(id);
            self.editors.remove(id);
            self.scrolls.remove(id);
            if self.hovered == Some(*id) {
                self.hovered = None;
            }
            if self.pressed == Some(*id) {
                self.pressed = None;
            }
            if self.key_pressed == Some(*id) {
                self.key_pressed = None;
            }
            if self.focused == Some(*id) {
                self.focused = None;
                focus_cleared = true;
            }
        }
        if focus_cleared {
            self.ime_preedit = None;
            self.events.push(super::UiEvent::FocusChanged(None));
        }
    }
}

fn visible_range(
    direction: Direction,
    rect: Rect,
    border: Edges,
    padding: Edges,
    offset: Point,
    extent: f32,
    count: usize,
) -> (usize, usize) {
    if count == 0 {
        return (0, 0);
    }
    let (offset_main, padding_start, viewport) = match direction {
        Direction::Column => (
            offset.y,
            padding.top,
            (rect.size.height - border.vertical()).max(0.0),
        ),
        Direction::Row => (
            offset.x,
            padding.left,
            (rect.size.width - border.horizontal()).max(0.0),
        ),
    };
    let start = (offset_main - padding_start).max(0.0);
    let first = (start / extent).floor() as usize;
    let last = ((start + viewport) / extent).ceil() as usize;
    let first = first.min(count);
    let last = last.max(first).min(count);
    (first, last)
}
