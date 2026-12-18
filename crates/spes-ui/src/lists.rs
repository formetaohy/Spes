use super::{ChangeOutcome, Ui};
use spes_data::{Path, Scope, resolve_path, resolve_value};
use spes_document::{Direction, NodeId};
use spes_geometry::{Edges, Point, Rect};
use std::collections::{BTreeMap, HashSet};

const DEFAULT_ITEM_EXTENT: f32 = 32.0;
const RECYCLE_LIMIT: usize = 16;

#[derive(Clone, Debug)]
struct ListAnchor {
    key: Option<String>,
    index: usize,
    intra: f32,
}

impl ListAnchor {
    fn offset(&self, keys: &[Option<String>], sizes: &[Option<f32>], extent: Option<f32>) -> f32 {
        let index = self
            .key
            .as_ref()
            .and_then(|key| {
                keys.iter()
                    .position(|slot| slot.as_deref() == Some(key.as_str()))
            })
            .unwrap_or_else(|| self.index.min(keys.len().saturating_sub(1)));
        if keys.is_empty() {
            return 0.0;
        }
        let prefix: f32 = (0..index)
            .map(|slot| item_size(sizes, slot, extent, estimate_size(sizes, extent)))
            .sum();
        prefix + self.intra
    }
}

#[derive(Clone, Copy)]
struct ListGeometry {
    direction: Direction,
    rect: Rect,
    border: Edges,
    padding: Edges,
    extent: Option<f32>,
    count: usize,
}

impl ListGeometry {
    fn viewport_main(self) -> f32 {
        match self.direction {
            Direction::Column => (self.rect.size.height - self.border.vertical()).max(0.0),
            Direction::Row => (self.rect.size.width - self.border.horizontal()).max(0.0),
        }
    }

    fn padding_start(self) -> f32 {
        match self.direction {
            Direction::Column => self.padding.top,
            Direction::Row => self.padding.left,
        }
    }

    fn clamp_offset(self, offset: f32, sizes: &[Option<f32>]) -> f32 {
        let estimate = estimate_size(sizes, self.extent);
        let total: f32 = (0..self.count)
            .map(|index| item_size(sizes, index, self.extent, estimate))
            .sum();
        offset.clamp(
            0.0,
            (total + self.padding_start() - self.viewport_main()).max(0.0),
        )
    }

    fn visible_range(self, offset: Point, sizes: &[Option<f32>]) -> (usize, usize, f32, f32, f32) {
        if self.count == 0 {
            return (0, 0, 0.0, 0.0, 0.0);
        }
        let offset_main = main_offset(offset, Some(self.direction));
        let viewport = self.viewport_main();
        let start = (offset_main - self.padding_start()).max(0.0);
        let end = start + viewport;
        let estimate = estimate_size(sizes, self.extent);
        let mut first = self.count;
        let mut last = self.count;
        let mut prefix_first = 0.0;
        let mut prefix_last = 0.0;
        let mut position = 0.0;
        for index in 0..self.count {
            let size = item_size(sizes, index, self.extent, estimate);
            if first == self.count && position + size > start {
                first = index;
                prefix_first = position;
            }
            position += size;
            if first != self.count && last == self.count && position >= end {
                last = index + 1;
                prefix_last = position;
            }
        }
        let total = position;
        if last == self.count {
            prefix_last = total;
        }
        if first == self.count {
            first = self.count;
            prefix_first = total;
            last = self.count;
            prefix_last = total;
        }
        last = last.max(first).min(self.count);
        let trailing = (total - prefix_last).max(0.0);
        (first, last, prefix_first, trailing, total)
    }
}

pub(crate) struct ListView {
    slots: BTreeMap<usize, NodeId>,
    direction: Option<Direction>,
    keys: Vec<Option<String>>,
    sizes: Vec<Option<f32>>,
    key_sizes: std::collections::HashMap<String, f32>,
    recycled: Vec<NodeId>,
}

impl ListView {
    fn new() -> Self {
        Self {
            slots: BTreeMap::new(),
            direction: None,
            keys: Vec::new(),
            sizes: Vec::new(),
            key_sizes: std::collections::HashMap::new(),
            recycled: Vec::new(),
        }
    }

    pub(crate) fn take_recycled(&mut self) -> Vec<NodeId> {
        std::mem::take(&mut self.recycled)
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
            let extent = self.document.node(list_id).list_extent();
            let count = self.store.expect(&source).as_list().len();
            let total = if let Some(extent) = extent {
                count as f32 * extent
            } else {
                count as f32 * DEFAULT_ITEM_EXTENT
            };
            self.document.ensure_list_content(list_id, total);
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
        let stale_lists: Vec<NodeId> = self
            .lists
            .keys()
            .copied()
            .filter(|id| !list_ids.contains(id))
            .collect();
        for id in stale_lists {
            if let Some(mut view) = self.lists.remove(&id) {
                for root in view.take_recycled() {
                    if self.document.contains(root) {
                        self.document.discard_list_item(root);
                    }
                }
            }
        }
        let mut layout_changed = false;
        let mut scene_changed = false;
        for list_id in list_ids {
            let Some(source) = self.document.node(list_id).list_source().cloned() else {
                continue;
            };
            let scope = self.document.node(list_id).scope().cloned();
            let source = resolve_path(&source, scope.as_ref());
            let extent = self.document.node(list_id).list_extent();
            let key_field = self.document.node(list_id).list_key().map(str::to_string);
            let count = self.store.expect(&source).as_list().len();
            let initial_total = if let Some(extent) = extent {
                count as f32 * extent
            } else {
                count as f32 * DEFAULT_ITEM_EXTENT
            };
            let content = match self.document.list_content(list_id) {
                Some(content) => content,
                None => {
                    let created = self.document.ensure_list_content(list_id, initial_total);
                    self.resolve_fresh(created);
                    self.layout
                        .insert_node(&self.document, &self.resolved, created, list_id);
                    layout_changed = true;
                    scene_changed = true;
                    created
                }
            };
            let mut view = self.lists.remove(&list_id).unwrap_or_else(ListView::new);
            let old_offset = self
                .scrolls
                .get(&list_id)
                .map_or(Point::ZERO, |state| state.offset);
            let keys = self.item_keys(&source, count, key_field.as_deref());
            let keys_changed = keys != view.keys;
            let old_anchor = anchor_at(
                &view.keys,
                &view.sizes,
                extent,
                main_offset(old_offset, view.direction),
            );
            let Some(rect) = self.layout.rect(list_id).copied() else {
                self.lists.insert(list_id, view);
                continue;
            };
            let Some(resolved) = self.resolved.get(&list_id) else {
                self.lists.insert(list_id, view);
                continue;
            };
            let direction = resolved.style.direction;
            let geometry = ListGeometry {
                direction,
                rect,
                border: resolved.style.border_width,
                padding: resolved.style.padding,
                extent,
                count,
            };
            let direction_changed = view.direction != Some(direction);
            if direction_changed {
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
                view.key_sizes.clear();
                view.sizes = vec![None; count];
            }
            if keys_changed {
                view.keys = keys;
                view.sizes = view
                    .keys
                    .iter()
                    .map(|key| {
                        key.as_ref()
                            .and_then(|key| view.key_sizes.get(key).copied())
                    })
                    .collect();
            } else if view.sizes.len() != count {
                view.sizes.resize(count, None);
            }
            let mut offset = old_offset;
            if (keys_changed || direction_changed)
                && let Some(anchor) = old_anchor
            {
                let target = anchor.offset(&view.keys, &view.sizes, extent);
                let target = geometry.clamp_offset(target, &view.sizes);
                set_main_offset(&mut offset, direction, target);
                if self.apply_scroll_offset(list_id, offset) {
                    scene_changed = true;
                }
            }
            let (first, last, leading, trailing, total) =
                geometry.visible_range(offset, &view.sizes);
            if self
                .document
                .set_list_layout(list_id, total, leading, trailing)
            {
                let outcome = self.recompute_node(content);
                layout_changed |= outcome.layout_changed;
                scene_changed |= outcome.scene_changed;
            }
            let stale: Vec<usize> = view
                .slots
                .keys()
                .copied()
                .filter(|index| *index < first || *index >= last)
                .collect();
            let mut freed = Vec::new();
            for index in stale {
                if let Some(root) = view.slots.remove(&index) {
                    freed.push(root);
                }
            }
            for index in first..last {
                if view.slots.contains_key(&index) {
                    continue;
                }
                let root = if let Some(root) = freed.pop() {
                    let nodes = self.document.rebind_list_item(list_id, root, index);
                    self.clear_subtree_state(&nodes);
                    for node in &nodes {
                        let outcome = self.recompute_node(*node);
                        layout_changed |= outcome.layout_changed;
                        scene_changed |= outcome.scene_changed;
                    }
                    root
                } else if let Some(root) = view.recycled.pop() {
                    let nodes = self.document.attach_list_item(list_id, root, index);
                    self.clear_subtree_state(&nodes);
                    for node in &nodes {
                        self.resolve_fresh(*node);
                        let parent = self
                            .document
                            .node(*node)
                            .parent()
                            .expect("a summoned list node has a parent");
                        self.layout
                            .insert_node(&self.document, &self.resolved, *node, parent);
                    }
                    layout_changed = true;
                    scene_changed = true;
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
            for root in freed {
                let nodes = self.document.subtree(root);
                self.clear_subtree_state(&nodes);
                if view.recycled.len() < RECYCLE_LIMIT {
                    let nodes = self.document.detach_list_item(root);
                    for id in &nodes {
                        self.resolved.remove(id);
                        self.dependencies.remove(*id);
                        self.list_sources.remove(id);
                    }
                    self.layout.remove_subtree(&self.document, content, &nodes);
                    view.recycled.push(root);
                } else {
                    let nodes = self.document.remove_list_item(root);
                    for id in &nodes {
                        self.resolved.remove(id);
                        self.dependencies.remove(*id);
                        self.list_sources.remove(id);
                    }
                    self.layout.remove_subtree(&self.document, content, &nodes);
                }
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
            if keys_changed {
                let current: Vec<(usize, NodeId)> = view
                    .slots
                    .iter()
                    .map(|(index, root)| (*index, *root))
                    .collect();
                for (index, root) in current {
                    let nodes = self.document.rebind_list_item(list_id, root, index);
                    for node in &nodes {
                        let outcome = self.recompute_node(*node);
                        layout_changed |= outcome.layout_changed;
                        scene_changed |= outcome.scene_changed;
                    }
                }
            }
            if !layout_changed
                && extent.is_none()
                && self.measure_items(list_id, geometry, &mut view, content)
            {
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

    fn measure_items(
        &mut self,
        list_id: NodeId,
        geometry: ListGeometry,
        view: &mut ListView,
        content: NodeId,
    ) -> bool {
        let direction = geometry.direction;
        if view.direction != Some(direction) {
            return false;
        }
        let mut changed = false;
        let old_offset = self
            .scrolls
            .get(&list_id)
            .map_or(Point::ZERO, |state| state.offset);
        let anchor = anchor_at(
            &view.keys,
            &view.sizes,
            None,
            main_offset(old_offset, Some(direction)),
        );
        for (index, root) in &view.slots {
            if self.layout.node_dirty(*root) {
                continue;
            }
            let Some(root_rect) = self.layout.rect(*root) else {
                continue;
            };
            let measured = match direction {
                Direction::Column => root_rect.size.height,
                Direction::Row => root_rect.size.width,
            };
            if !measured.is_finite() || measured < 0.0 {
                continue;
            }
            let previous = view.sizes.get(*index).copied().flatten();
            if previous.is_none_or(|value| (value - measured).abs() > 0.01) {
                if let Some(slot) = view.sizes.get_mut(*index) {
                    *slot = Some(measured);
                }
                if let Some(Some(key)) = view.keys.get(*index) {
                    view.key_sizes.insert(key.clone(), measured);
                }
                changed = true;
            }
        }
        if !changed {
            return false;
        }
        let mut offset = old_offset;
        if let Some(anchor) = anchor {
            let target = anchor.offset(&view.keys, &view.sizes, None);
            let target = geometry.clamp_offset(target, &view.sizes);
            set_main_offset(&mut offset, direction, target);
        }
        let mut scene_changed = self.apply_scroll_offset(list_id, offset);
        let (_, _, leading, trailing, total) = geometry.visible_range(offset, &view.sizes);
        if self
            .document
            .set_list_layout(list_id, total, leading, trailing)
        {
            let outcome = self.recompute_node(content);
            scene_changed |= outcome.scene_changed;
        }
        scene_changed
    }

    fn apply_scroll_offset(&mut self, list_id: NodeId, offset: Point) -> bool {
        let Some(state) = self.scrolls.get_mut(&list_id) else {
            return false;
        };
        if state.offset == offset {
            return false;
        }
        state.offset = offset;
        state.velocity = Point::ZERO;
        self.layout.set_scroll_offset(list_id, offset);
        self.layout.refresh_scrolled(&self.document);
        true
    }

    fn item_keys(
        &self,
        source: &Path,
        count: usize,
        key_field: Option<&str>,
    ) -> Vec<Option<String>> {
        let Some(field) = key_field else {
            return vec![None; count];
        };
        let path = Path::parse(&format!("item.{field}"));
        let mut seen = HashSet::new();
        (0..count)
            .map(|index| {
                let scope = Scope::list(source.clone(), index);
                let value = resolve_value(&self.store, &path, Some(&scope));
                let key = value.display_text();
                assert!(
                    seen.insert(key.clone()),
                    "list item keys are unique, found duplicate {key:?}"
                );
                Some(key)
            })
            .collect()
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

fn main_offset(offset: Point, direction: Option<Direction>) -> f32 {
    match direction.unwrap_or(Direction::Column) {
        Direction::Column => offset.y,
        Direction::Row => offset.x,
    }
}

fn set_main_offset(offset: &mut Point, direction: Direction, value: f32) {
    match direction {
        Direction::Column => offset.y = value,
        Direction::Row => offset.x = value,
    }
}

fn estimate_size(sizes: &[Option<f32>], extent: Option<f32>) -> f32 {
    if let Some(extent) = extent {
        return extent;
    }
    let mut sum = 0.0;
    let mut count = 0;
    for size in sizes.iter().flatten() {
        sum += size;
        count += 1;
    }
    if count == 0 {
        DEFAULT_ITEM_EXTENT
    } else {
        sum / count as f32
    }
}

fn item_size(sizes: &[Option<f32>], index: usize, extent: Option<f32>, estimate: f32) -> f32 {
    if let Some(extent) = extent {
        extent
    } else {
        sizes.get(index).copied().flatten().unwrap_or(estimate)
    }
}

fn anchor_at(
    keys: &[Option<String>],
    sizes: &[Option<f32>],
    extent: Option<f32>,
    offset: f32,
) -> Option<ListAnchor> {
    if keys.is_empty() {
        return None;
    }
    let estimate = estimate_size(sizes, extent);
    let offset = offset.max(0.0);
    let mut position = 0.0;
    for index in 0..keys.len() {
        let size = item_size(sizes, index, extent, estimate);
        if position + size > offset || index + 1 == keys.len() {
            return Some(ListAnchor {
                key: keys[index].clone(),
                index,
                intra: offset - position,
            });
        }
        position += size;
    }
    None
}
