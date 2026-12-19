use super::{ChangeOutcome, Ui, UiResources};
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
    fn offset(
        &self,
        keys: &[Option<String>],
        sizes: &[Option<f32>],
        extent: Option<f32>,
        columns: Option<usize>,
    ) -> f32 {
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
        if let (Some(columns), Some(extent)) = (columns, extent) {
            return (index / columns) as f32 * extent + self.intra;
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
    columns: Option<usize>,
    rect: Rect,
    border: Edges,
    padding: Edges,
    extent: Option<f32>,
    count: usize,
}

impl ListGeometry {
    fn grid(self) -> Option<(usize, f32)> {
        self.columns.map(|columns| {
            (
                columns,
                self.extent.expect("a grid list declares item_extent"),
            )
        })
    }

    fn viewport_main(self) -> f32 {
        match self.direction {
            Direction::Column => (self.rect.size.height - self.border.vertical()).max(0.0),
            Direction::Row => (self.rect.size.width - self.border.horizontal()).max(0.0),
        }
    }

    fn padding_start(self) -> f32 {
        if self.grid().is_some() {
            return self.padding.top;
        }
        match self.direction {
            Direction::Column => self.padding.top,
            Direction::Row => self.padding.left,
        }
    }

    fn total_extent(self, sizes: &[Option<f32>]) -> f32 {
        if let Some((columns, extent)) = self.grid() {
            return self.count.div_ceil(columns) as f32 * extent;
        }
        let estimate = estimate_size(sizes, self.extent);
        (0..self.count)
            .map(|index| item_size(sizes, index, self.extent, estimate))
            .sum()
    }

    fn clamp_offset(self, offset: f32, sizes: &[Option<f32>]) -> f32 {
        let total = self.total_extent(sizes);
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
        if let Some((columns, extent)) = self.grid() {
            let rows = self.count.div_ceil(columns);
            let total = rows as f32 * extent;
            let first_row = ((start / extent).floor() as usize).min(rows);
            if first_row >= rows {
                return (self.count, self.count, total, 0.0, total);
            }
            let last_row = ((end / extent).ceil() as usize)
                .min(rows)
                .max(first_row + 1);
            let first = first_row * columns;
            let last = (last_row * columns).min(self.count);
            let leading = first_row as f32 * extent;
            let trailing = (rows - last_row) as f32 * extent;
            return (first, last, leading, trailing, total);
        }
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
    columns: Option<usize>,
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
            columns: None,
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
            let columns = self.document.node(list_id).list_columns();
            let count = self.store.expect(&source).as_list().len();
            let total = if let Some((columns, extent)) = columns.zip(extent) {
                count.div_ceil(columns) as f32 * extent
            } else if let Some(extent) = extent {
                count as f32 * extent
            } else {
                count as f32 * DEFAULT_ITEM_EXTENT
            };
            self.document.ensure_list_content(list_id, total);
        }
        self.lists.clear();
        self.document.take_changes();
    }

    pub(crate) fn sync_lists(&mut self, resources: &mut UiResources) -> ChangeOutcome {
        let mut list_ids: Vec<NodeId> = std::mem::take(&mut self.dirty_lists)
            .into_iter()
            .filter(|id| {
                self.document.contains(*id)
                    && self.list_nodes.contains(id)
                    && self.document.node(*id).list_source().is_some()
            })
            .collect();
        list_ids.sort_by_key(|id| id.as_u64());
        let mut layout_changed = false;
        let mut scene_changed = false;
        for list_id in list_ids {
            let Some(source) = self.document.node(list_id).list_source().cloned() else {
                continue;
            };
            let scope = self.document.node(list_id).scope().cloned();
            let source = resolve_path(&source, scope.as_ref());
            let extent = self.document.node(list_id).list_extent();
            let columns = self.document.node(list_id).list_columns();
            let key_field = self.document.node(list_id).list_key().map(str::to_string);
            let count = self.store.expect(&source).as_list().len();
            let initial_total = if let Some((columns, extent)) = columns.zip(extent) {
                count.div_ceil(columns) as f32 * extent
            } else if let Some(extent) = extent {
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
                columns,
                main_offset(old_offset, view.direction),
            );
            let Some(rect) = self.layout.rect(list_id).copied() else {
                self.lists.insert(list_id, view);
                self.dirty_lists.remove(&list_id);
                continue;
            };
            let Some(resolved) = self.resolved.get(&list_id) else {
                self.lists.insert(list_id, view);
                self.dirty_lists.remove(&list_id);
                continue;
            };
            let direction = resolved.style.direction;
            let geometry = ListGeometry {
                direction,
                columns,
                rect,
                border: resolved.style.border_width,
                padding: resolved.style.padding,
                extent,
                count,
            };
            let mode_changed = view.direction != Some(direction) || view.columns != columns;
            if mode_changed {
                let existing: Vec<(usize, NodeId)> = view
                    .slots
                    .iter()
                    .map(|(index, root)| (*index, *root))
                    .collect();
                for (index, root) in existing {
                    let nodes = self.document.rebind_list_item(list_id, root, index);
                    for node in &nodes {
                        let outcome = self.recompute_node(resources, *node);
                        layout_changed |= outcome.layout_changed;
                        scene_changed |= outcome.scene_changed;
                    }
                }
                view.direction = Some(direction);
                view.columns = columns;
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
            if (keys_changed || mode_changed)
                && let Some(anchor) = old_anchor
            {
                let target = anchor.offset(&view.keys, &view.sizes, extent, columns);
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
                let outcome = self.recompute_node(resources, content);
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
                        let outcome = self.recompute_node(resources, *node);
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
                        let outcome = self.recompute_node(resources, *node);
                        layout_changed |= outcome.layout_changed;
                        scene_changed |= outcome.scene_changed;
                    }
                }
            }
            if extent.is_none()
                && self.measure_items(resources, list_id, geometry, &mut view, content)
            {
                layout_changed = true;
                scene_changed = true;
            }
            self.lists.insert(list_id, view);
            self.dirty_lists.remove(&list_id);
        }
        ChangeOutcome {
            layout_changed,
            scene_changed,
        }
    }

    fn measure_items(
        &mut self,
        resources: &mut UiResources,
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
            None,
            main_offset(old_offset, Some(direction)),
        );
        for (index, root) in &view.slots {
            if self.layout.node_dirty(*root) {
                continue;
            }
            let Some(root_box) = self.layout.layout_box(*root) else {
                continue;
            };
            let measured = match direction {
                Direction::Column => root_box.size.height,
                Direction::Row => root_box.size.width,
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
            let target = anchor.offset(&view.keys, &view.sizes, None, None);
            let target = geometry.clamp_offset(target, &view.sizes);
            set_main_offset(&mut offset, direction, target);
        }
        let mut scene_changed = self.apply_scroll_offset(list_id, offset);
        let (_, _, leading, trailing, total) = geometry.visible_range(offset, &view.sizes);
        if self
            .document
            .set_list_layout(list_id, total, leading, trailing)
        {
            let outcome = self.recompute_node(resources, content);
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
        state.tracking = false;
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

    fn teardown_nested_lists(&mut self, root: NodeId) {
        let ids = self.document.subtree(root);
        for id in ids {
            if self.document.contains(id)
                && self.document.node(id).list_source().is_some()
                && self.lists.contains_key(&id)
            {
                self.clear_list_view_tree(id);
            }
        }
    }

    fn clear_list_view_tree(&mut self, list_id: NodeId) {
        let Some(mut view) = self.lists.remove(&list_id) else {
            return;
        };
        for root in view.take_recycled() {
            if self.document.contains(root) {
                let nodes = self.document.discard_list_item(root);
                for id in &nodes {
                    self.forget_node(*id);
                }
            }
        }
        let slots: Vec<NodeId> = view.slots.into_values().collect();
        for slot in slots {
            if !self.document.contains(slot) {
                continue;
            }
            self.teardown_nested_lists(slot);
            let Some(content) = self.document.list_content(list_id) else {
                break;
            };
            let nodes = self.document.remove_list_item(slot);
            self.layout.remove_subtree(&self.document, content, &nodes);
            for id in &nodes {
                self.forget_node(*id);
            }
        }
    }

    fn clear_subtree_state(&mut self, nodes: &[NodeId]) {
        let mut focus_cleared = false;
        for id in nodes {
            self.animations.remove(id);
            self.layout_animations.remove(id);
            self.layout.clear_local_override(*id);
            self.editors.remove(id);
            self.scrolls.remove(id);
            self.pointer_invalidated(*id);
            if self.key_pressed == Some(*id) {
                self.key_pressed = None;
            }
            if self.focused == Some(*id) {
                self.focused = None;
                self.focus_visible = false;
                self.focus_ring_dirty = true;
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
    columns: Option<usize>,
    offset: f32,
) -> Option<ListAnchor> {
    if keys.is_empty() {
        return None;
    }
    if let (Some(columns), Some(extent)) = (columns, extent) {
        let rows = keys.len().div_ceil(columns);
        let offset = offset.max(0.0);
        let row = ((offset / extent).floor() as usize).min(rows - 1);
        let index = row * columns;
        return Some(ListAnchor {
            key: keys.get(index).cloned().flatten(),
            index,
            intra: offset - row as f32 * extent,
        });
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
