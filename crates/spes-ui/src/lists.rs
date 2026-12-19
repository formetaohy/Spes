use super::{ChangeOutcome, Ui, UiEvent, UiResources};
use crate::input::{Key, KeyInput, KeyState, NamedKey, PointerId, PointerKind};
use crate::semantics::{ReorderDirection, ReorderOptions};
use spes_color::Color;
use spes_data::{Path, Scope, Value, resolve_path, resolve_value};
use spes_document::{
    Background, Dimension, Direction, Display, Insets, Node, NodeId, Position, Style,
};
use spes_geometry::{Corners, Edges, Point, Rect};
use std::collections::{BTreeMap, HashMap, HashSet};

const DEFAULT_ITEM_EXTENT: f32 = 32.0;
const RECYCLE_LIMIT: usize = 16;
const REORDER_Z_INDEX: i32 = 70_000;
const REORDER_SLOP: f32 = 4.0;
const REORDER_LINE: f32 = 2.0;
const TOUCH_LONG_PRESS_MS: f32 = 450.0;
const AUTO_SCROLL_EDGE: f32 = 32.0;
const AUTO_SCROLL_SPEED: f32 = 900.0;

pub(crate) struct ReorderDrag {
    pub pointer: PointerId,
    pub list: NodeId,
    pub from: usize,
    pub target_list: NodeId,
    pub start: Point,
    pub position: Point,
    pub active: bool,
    pub touch: bool,
    pub hold_ms: f32,
    pub auto_scroll: Point,
    pub target: Option<usize>,
    pub indicator: Option<NodeId>,
    pub indicator_rect: Option<Rect>,
}

pub(crate) fn reorder_destination(
    count: usize,
    from: usize,
    columns: Option<usize>,
    direction: Direction,
    movement: ReorderDirection,
) -> Option<usize> {
    if from >= count {
        return None;
    }
    let to = match (columns, direction, movement) {
        (Some(columns), _, ReorderDirection::Up) => from.checked_sub(columns)?,
        (Some(columns), _, ReorderDirection::Down) => {
            let to = from.checked_add(columns)?;
            (to < count).then_some(to)?
        }
        (Some(columns), _, ReorderDirection::Left) => {
            (!from.is_multiple_of(columns)).then(|| from - 1)?
        }
        (Some(columns), _, ReorderDirection::Right) => {
            (from % columns + 1 < columns && from + 1 < count).then(|| from + 1)?
        }
        (None, Direction::Column, ReorderDirection::Up) => from.checked_sub(1)?,
        (None, Direction::Column, ReorderDirection::Down) => {
            (from + 1 < count).then(|| from + 1)?
        }
        (None, Direction::Row, ReorderDirection::Left) => from.checked_sub(1)?,
        (None, Direction::Row, ReorderDirection::Right) => (from + 1 < count).then(|| from + 1)?,
        _ => return None,
    };
    Some(to)
}

pub(crate) fn reorder_options(
    count: usize,
    from: usize,
    columns: Option<usize>,
    direction: Direction,
) -> ReorderOptions {
    ReorderOptions {
        up: reorder_destination(count, from, columns, direction, ReorderDirection::Up).is_some(),
        down: reorder_destination(count, from, columns, direction, ReorderDirection::Down)
            .is_some(),
        left: reorder_destination(count, from, columns, direction, ReorderDirection::Left)
            .is_some(),
        right: reorder_destination(count, from, columns, direction, ReorderDirection::Right)
            .is_some(),
    }
}

#[derive(Clone, Copy)]
struct ReorderPlacement {
    target: usize,
    indicator: Rect,
}

#[derive(Clone, Debug)]
struct ListAnchor {
    key: Option<String>,
    index: usize,
    intra: f32,
}

impl ListAnchor {
    fn offset(&self, view: &ListView, extent: Option<f32>, columns: Option<usize>) -> f32 {
        if view.keys.is_empty() {
            return 0.0;
        }
        let index = self
            .key
            .as_ref()
            .and_then(|key| {
                view.keys
                    .iter()
                    .position(|slot| slot.as_deref() == Some(key.as_str()))
            })
            .unwrap_or_else(|| self.index.min(view.keys.len() - 1));
        if let (Some(columns), Some(extent)) = (columns, extent) {
            return (index / columns) as f32 * extent + self.intra;
        }
        view.index.prefix(index, extent) + self.intra
    }
}

#[derive(Clone, Default)]
struct LayoutIndex {
    count: usize,
    size_sum: f64,
    measured: usize,
    size_tree: Vec<f64>,
    count_tree: Vec<u32>,
}

impl LayoutIndex {
    fn new(sizes: &[Option<f32>]) -> Self {
        let count = sizes.len();
        let mut size_tree = vec![0.0; count + 1];
        let mut count_tree = vec![0u32; count + 1];
        let mut size_sum = 0.0;
        let mut measured = 0usize;
        for (index, slot) in sizes.iter().enumerate() {
            if let Some(value) = *slot {
                size_tree[index + 1] = f64::from(value);
                count_tree[index + 1] = 1;
                size_sum += f64::from(value);
                measured += 1;
            }
        }
        for index in 1..=count {
            let parent = index + index.isolate_lowest_one();
            if parent <= count {
                size_tree[parent] += size_tree[index];
                count_tree[parent] += count_tree[index];
            }
        }
        Self {
            count,
            size_sum,
            measured,
            size_tree,
            count_tree,
        }
    }

    fn update(&mut self, index: usize, previous: Option<f32>, current: Option<f32>) {
        assert!(
            index < self.count,
            "a measured list index belongs to the list"
        );
        let old = previous.map_or(0.0, f64::from);
        let new = current.map_or(0.0, f64::from);
        let delta = new - old;
        self.size_sum += delta;
        let count_delta = match (previous.is_some(), current.is_some()) {
            (false, true) => {
                self.measured += 1;
                1i64
            }
            (true, false) => {
                self.measured -= 1;
                -1i64
            }
            _ => 0,
        };
        let mut position = index + 1;
        while position <= self.count {
            self.size_tree[position] += delta;
            if count_delta > 0 {
                self.count_tree[position] += 1;
            } else if count_delta < 0 {
                self.count_tree[position] -= 1;
            }
            position += position.isolate_lowest_one();
        }
    }

    fn estimate(&self, extent: Option<f32>) -> f32 {
        if let Some(extent) = extent {
            return extent;
        }
        if self.measured == 0 {
            DEFAULT_ITEM_EXTENT
        } else {
            (self.size_sum / self.measured as f64) as f32
        }
    }

    fn prefix64(&self, end: usize, extent: Option<f32>) -> f64 {
        let end = end.min(self.count);
        if let Some(extent) = extent {
            return end as f64 * f64::from(extent);
        }
        let estimate = f64::from(self.estimate(None));
        let mut size = 0.0;
        let mut measured = 0u32;
        let mut position = end;
        while position > 0 {
            size += self.size_tree[position];
            measured += self.count_tree[position];
            position -= position.isolate_lowest_one();
        }
        size + estimate * (end as u32 - measured) as f64
    }

    fn prefix(&self, end: usize, extent: Option<f32>) -> f32 {
        self.prefix64(end, extent) as f32
    }

    fn total(&self, extent: Option<f32>) -> f32 {
        self.prefix(self.count, extent)
    }

    fn containing(&self, offset: f32, extent: Option<f32>) -> usize {
        if self.count == 0 || offset <= 0.0 {
            return 0;
        }
        if let Some(extent) = extent {
            let index = (f64::from(offset) / f64::from(extent)).floor() as usize;
            return index.min(self.count);
        }
        if f64::from(offset) >= self.prefix64(self.count, None) {
            return self.count;
        }
        let mut low = 0usize;
        let mut high = self.count;
        while low < high {
            let middle = low + (high - low) / 2;
            if self.prefix64(middle + 1, None) > f64::from(offset) {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        low
    }

    fn boundary(&self, offset: f32, extent: Option<f32>) -> usize {
        if self.count == 0 || offset <= 0.0 {
            return 0;
        }
        if let Some(extent) = extent {
            let rows = (f64::from(offset) / f64::from(extent)).ceil();
            return (rows as usize).min(self.count);
        }
        if f64::from(offset) >= self.prefix64(self.count, None) {
            return self.count;
        }
        let mut low = 0usize;
        let mut high = self.count;
        while low < high {
            let middle = low + (high - low) / 2;
            if self.prefix64(middle, None) >= f64::from(offset) {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        low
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

    fn total_extent(self, view: &ListView) -> f32 {
        if let Some((columns, extent)) = self.grid() {
            return self.count.div_ceil(columns) as f32 * extent;
        }
        view.index.total(self.extent)
    }

    fn clamp_offset(self, offset: f32, view: &ListView) -> f32 {
        let total = self.total_extent(view);
        offset.clamp(
            0.0,
            (total + self.padding_start() - self.viewport_main()).max(0.0),
        )
    }

    fn visible_range(self, offset: Point, view: &ListView) -> (usize, usize, f32, f32, f32) {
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
        let total = view.index.total(self.extent);
        let first = if start >= total {
            self.count
        } else {
            view.index.containing(start, self.extent)
        };
        let last = if first >= self.count || end >= total {
            self.count
        } else if end <= 0.0 {
            0
        } else {
            view.index.boundary(end, self.extent).max(first)
        }
        .min(self.count);
        let leading = view.index.prefix(first, self.extent);
        let prefix_last = view.index.prefix(last, self.extent);
        let trailing = (total - prefix_last).max(0.0);
        (first, last, leading, trailing, total)
    }
}

pub(crate) struct ListView {
    slots: BTreeMap<usize, NodeId>,
    direction: Option<Direction>,
    columns: Option<usize>,
    keys: Vec<Option<String>>,
    sizes: Vec<Option<f32>>,
    key_sizes: HashMap<String, f32>,
    recycled: Vec<NodeId>,
    index: LayoutIndex,
}

#[derive(Clone, Copy)]
pub(crate) enum ListAlignment {
    Start,
    End,
    Nearest,
}

impl ListView {
    fn new() -> Self {
        Self {
            slots: BTreeMap::new(),
            direction: None,
            columns: None,
            keys: Vec::new(),
            sizes: Vec::new(),
            key_sizes: HashMap::new(),
            recycled: Vec::new(),
            index: LayoutIndex::default(),
        }
    }

    pub(crate) fn take_recycled(&mut self) -> Vec<NodeId> {
        std::mem::take(&mut self.recycled)
    }

    fn reset_sizes(&mut self, keys: Vec<Option<String>>, keep_key_sizes: bool) {
        self.keys = keys;
        let sizes: Vec<Option<f32>> = self
            .keys
            .iter()
            .map(|key| {
                key.as_ref().and_then(|key| {
                    keep_key_sizes
                        .then(|| self.key_sizes.get(key).copied())
                        .flatten()
                })
            })
            .collect();
        self.sizes = sizes;
        self.index = LayoutIndex::new(&self.sizes);
    }

    fn mark_measured(&mut self, index: usize, extent: f32) {
        let Some(slot) = self.sizes.get_mut(index) else {
            return;
        };
        let previous = *slot;
        *slot = Some(extent);
        self.index.update(index, previous, Some(extent));
        if let Some(Some(key)) = self.keys.get(index) {
            self.key_sizes.insert(key.clone(), extent);
        }
    }

    fn item_extent(&self, index: usize, extent: Option<f32>) -> f32 {
        if let Some(extent) = extent {
            return extent;
        }
        self.sizes
            .get(index)
            .copied()
            .flatten()
            .unwrap_or_else(|| self.index.estimate(None))
    }

    fn anchor_at(
        &self,
        extent: Option<f32>,
        columns: Option<usize>,
        offset: f32,
    ) -> Option<ListAnchor> {
        if self.keys.is_empty() {
            return None;
        }
        if let (Some(columns), Some(extent)) = (columns, extent) {
            let rows = self.keys.len().div_ceil(columns);
            let offset = offset.max(0.0);
            let row = ((offset / extent).floor() as usize).min(rows - 1);
            let index = row * columns;
            return Some(ListAnchor {
                key: self.keys.get(index).cloned().flatten(),
                index,
                intra: offset - row as f32 * extent,
            });
        }
        let offset = offset.max(0.0);
        let mut index = self.index.containing(offset, extent);
        if index >= self.keys.len() {
            index = self.keys.len() - 1;
        }
        let position = self.index.prefix(index, extent);
        Some(ListAnchor {
            key: self.keys[index].clone(),
            index,
            intra: offset - position,
        })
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
            let total = if let Some(table) = self.document.node(list_id).table().cloned() {
                table.header_height() + count as f32 * table.row_extent()
            } else if let Some((columns, extent)) = columns.zip(extent) {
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
            if self.document.node(list_id).table().is_some() {
                let outcome = self.sync_table(resources, list_id);
                layout_changed |= outcome.layout_changed;
                scene_changed |= outcome.scene_changed;
                continue;
            }
            if self.document.node(list_id).tree().is_some() {
                let outcome = self.sync_tree(resources, list_id);
                layout_changed |= outcome.layout_changed;
                scene_changed |= outcome.scene_changed;
                continue;
            }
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
            let old_anchor =
                view.anchor_at(extent, columns, main_offset(old_offset, view.direction));
            let keys = self.item_keys(&source, count, key_field.as_deref());
            let old_keys = std::mem::replace(&mut view.keys, keys);
            let keys_changed = view.keys != old_keys;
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
                view.index = LayoutIndex::new(&view.sizes);
            }
            if keys_changed {
                let keys = std::mem::take(&mut view.keys);
                view.reset_sizes(keys, !mode_changed);
            }
            let mut offset = old_offset;
            if (keys_changed || mode_changed)
                && let Some(anchor) = old_anchor
            {
                let target = anchor.offset(&view, extent, columns);
                let target = geometry.clamp_offset(target, &view);
                set_main_offset(&mut offset, direction, target);
                if self.apply_scroll_offset(list_id, offset) {
                    scene_changed = true;
                }
            }
            let (first, last, leading, trailing, total) = geometry.visible_range(offset, &view);
            if self
                .document
                .set_list_layout(list_id, total, leading, trailing)
            {
                let outcome = self.recompute_node(resources, content);
                layout_changed |= outcome.layout_changed;
                scene_changed |= outcome.scene_changed;
            }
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
            for index in first..last {
                if slots.contains_key(&index) {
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
                slots.insert(index, root);
            }
            view.slots = slots;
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
        let anchor = view.anchor_at(None, None, main_offset(old_offset, Some(direction)));
        let mut measured_slots = Vec::new();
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
                measured_slots.push((*index, measured));
            }
        }
        for (index, measured) in measured_slots {
            view.mark_measured(index, measured);
            changed = true;
        }
        if !changed {
            return false;
        }
        let mut offset = old_offset;
        if let Some(anchor) = anchor {
            let target = anchor.offset(view, None, None);
            let target = geometry.clamp_offset(target, view);
            set_main_offset(&mut offset, direction, target);
        }
        let mut scene_changed = self.apply_scroll_offset(list_id, offset);
        let (_, _, leading, trailing, total) = geometry.visible_range(offset, view);
        if self
            .document
            .set_list_layout(list_id, total, leading, trailing)
        {
            let outcome = self.recompute_node(resources, content);
            scene_changed |= outcome.scene_changed;
        }
        scene_changed
    }

    pub fn scroll_to_item(&mut self, list: NodeId, index: usize) -> bool {
        self.with_resources(|ui, resources| {
            ui.scroll_to_list_item_with(resources, list, index, ListAlignment::Start)
        })
    }

    pub fn ensure_item_visible(&mut self, list: NodeId, index: usize) -> bool {
        self.with_resources(|ui, resources| {
            ui.scroll_to_list_item_with(resources, list, index, ListAlignment::Nearest)
        })
    }

    fn scroll_to_list_item_with(
        &mut self,
        resources: &mut UiResources,
        list: NodeId,
        index: usize,
        alignment: ListAlignment,
    ) -> bool {
        self.update_with(resources);
        assert!(
            self.document.contains(list) && self.document.node(list).list_source().is_some(),
            "the scroll target {list:?} is a list container"
        );
        if self.document.node(list).tree().is_some() {
            return self.scroll_tree_item_with(resources, list, index, alignment);
        }
        let source = self
            .document
            .node(list)
            .list_source()
            .expect("the node is a list")
            .clone();
        let scope = self.document.node(list).scope().cloned();
        let source = resolve_path(&source, scope.as_ref());
        let count = self.store.expect(&source).as_list().len();
        assert!(
            index < count,
            "the scroll target index {index} lies within the list length {count}"
        );
        let extent = self.document.node(list).list_extent();
        let columns = self.document.node(list).list_columns();
        let Some(rect) = self.layout.rect(list).copied() else {
            return false;
        };
        let Some(resolved) = self.resolved.get(&list) else {
            return false;
        };
        let Some(view) = self.lists.get(&list) else {
            return false;
        };
        let geometry = ListGeometry {
            direction: resolved.style.direction,
            columns,
            rect,
            border: resolved.style.border_width,
            padding: resolved.style.padding,
            extent,
            count,
        };
        let (item_start, item_size) = if let Some((columns, extent)) = columns.zip(extent) {
            ((index / columns) as f32 * extent, extent)
        } else {
            (
                view.index.prefix(index, extent),
                view.item_extent(index, extent),
            )
        };
        let viewport = geometry.viewport_main();
        let padding = geometry.padding_start();
        let current_offset = self
            .scrolls
            .get(&list)
            .map_or(Point::ZERO, |state| state.offset);
        let current_start =
            (main_offset(current_offset, Some(geometry.direction)) - padding).max(0.0);
        let align = match alignment {
            ListAlignment::Nearest => {
                if item_start >= current_start && item_start + item_size <= current_start + viewport
                {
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
            ListAlignment::End => item_start + item_size - viewport,
            ListAlignment::Nearest => unreachable!("nearest alignment resolves to start or end"),
        };
        let target_main = geometry.clamp_offset(padding + raw, view);
        let mut target = current_offset;
        set_main_offset(&mut target, geometry.direction, target_main);
        let Some(state) = self.scrolls.get_mut(&list) else {
            return false;
        };
        if !state.scroll_to(target) {
            return false;
        }
        let target = state.offset;
        self.layout.set_scroll_offset(list, target);
        self.settle_scroll(resources);
        true
    }

    pub(crate) fn apply_scroll_offset(&mut self, list_id: NodeId, offset: Point) -> bool {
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

    fn list_data_path(&self, list: NodeId) -> Path {
        assert!(
            self.document.contains(list),
            "list node {list:?} belongs to the document"
        );
        let source = self
            .document
            .node(list)
            .list_source()
            .cloned()
            .unwrap_or_else(|| panic!("node {list:?} is a list container"));
        let scope = self.document.node(list).scope().cloned();
        resolve_path(&source, scope.as_ref())
    }

    pub(crate) fn list_item_count(&self, list: NodeId) -> usize {
        let source = self.list_data_path(list);
        self.store.expect(&source).as_list().len()
    }

    pub(crate) fn reorder_candidate_at(&self, hit: NodeId) -> Option<(NodeId, usize)> {
        let mut current = Some(hit);
        while let Some(id) = current {
            if self.is_editable(id)
                || self.is_slider_writable(id)
                || self.document.node(id).drag_source().is_some()
            {
                return None;
            }
            let parent = self.document.node(id).parent()?;
            if let Some(list) = self.document.node(parent).parent()
                && let Some(content) = self.document.list_content(list)
                && content == parent
            {
                if !self.document.node(list).reorderable() {
                    return None;
                }
                let resolved = self.resolved.get(&list)?;
                if !resolved.visible || resolved.disabled || resolved.style.display == Display::None
                {
                    return None;
                }
                let index = self.document.node(id).scope()?.index();
                return Some((list, index));
            }
            current = self.document.node(id).parent();
        }
        None
    }

    pub(crate) fn begin_reorder_candidate(
        &mut self,
        pointer: PointerId,
        position: Point,
        hit: NodeId,
    ) -> bool {
        if self.reorder.is_some() {
            return false;
        }
        let Some((list, from)) = self.reorder_candidate_at(hit) else {
            return false;
        };
        let count = self.list_item_count(list);
        if count < 2 || from >= count {
            return false;
        }
        let touch = self
            .pointers
            .get(&pointer)
            .is_some_and(|state| state.kind == PointerKind::Touch);
        self.reorder = Some(ReorderDrag {
            pointer,
            list,
            from,
            target_list: list,
            start: position,
            position,
            active: false,
            touch,
            hold_ms: 0.0,
            auto_scroll: Point::ZERO,
            target: None,
            indicator: None,
            indicator_rect: None,
        });
        true
    }

    fn reorder_list_usable(&self, list: NodeId) -> bool {
        self.document.contains(list)
            && self.document.node(list).reorderable()
            && self.document.node(list).list_source().is_some()
            && self.lists.contains_key(&list)
            && self.resolved.get(&list).is_some_and(|resolved| {
                resolved.visible && !resolved.disabled && resolved.style.display != Display::None
            })
    }

    fn reorder_list_at(&self, point: Point) -> Option<NodeId> {
        let contains = |list: NodeId| {
            let Some(rect) = self.layout.rect(list).copied() else {
                return false;
            };
            let Some(resolved) = self.resolved.get(&list) else {
                return false;
            };
            let local = self.layout.transform(list).inverse().apply(point);
            rect.rounded_contains_with(local, resolved.style.radius, resolved.style.corner_shape)
                && !self.clipped_by_ancestor(list, point)
                && self.in_pointer_scope(list)
        };
        let hit = self.hit_test_current(point);
        if let Some(hit) = hit {
            let mut current = Some(hit);
            while let Some(id) = current {
                if self.reorder_list_usable(id) && contains(id) {
                    return Some(id);
                }
                current = self.document.node(id).parent();
            }
            for id in spes_document::paint_order(&self.document, &self.resolved)
                .into_iter()
                .rev()
            {
                if self.reorder_list_usable(id) && self.is_within(hit, id) && contains(id) {
                    return Some(id);
                }
            }
            return None;
        }
        spes_document::paint_order(&self.document, &self.resolved)
            .into_iter()
            .rev()
            .find(|id| self.reorder_list_usable(*id) && contains(*id))
    }

    fn reorder_target_allowed(&self, source: NodeId, from: usize, target: NodeId) -> bool {
        if target == source {
            return true;
        }
        if !self.reorder_list_usable(target) {
            return false;
        }
        let source_path = self.list_data_path(source);
        let target_path = self.list_data_path(target);
        if target_path == source_path || target_path.starts_with(&source_path) {
            return false;
        }
        if let Some(root) = self
            .lists
            .get(&source)
            .and_then(|view| view.slots.get(&from).copied())
            && self.is_within(root, target)
        {
            return false;
        }
        true
    }

    fn reorder_target_placement(
        &self,
        source: NodeId,
        from: usize,
        point: Point,
    ) -> Option<(NodeId, ReorderPlacement)> {
        let target = self.reorder_list_at(point)?;
        if target != source {
            if !self.reorder_target_allowed(source, from, target) {
                return None;
            }
            let placement = self.reorder_placement(target, None, point)?;
            return Some((target, placement));
        }
        let placement = self.reorder_placement(source, Some(from), point)?;
        Some((source, placement))
    }

    fn reorder_auto_scroll(&self, list: NodeId, point: Point) -> Point {
        let Some(state) = self.scrolls.get(&list) else {
            return Point::ZERO;
        };
        if state.limit.width <= 0.0 && state.limit.height <= 0.0 {
            return Point::ZERO;
        }
        let Some(rect) = self.layout.rect(list).copied() else {
            return Point::ZERO;
        };
        let Some(resolved) = self.resolved.get(&list) else {
            return Point::ZERO;
        };
        let local = self.layout.transform(list).inverse().apply(point);
        let inner = rect.inset(resolved.style.border_width);
        if inner.size.width <= 0.0 || inner.size.height <= 0.0 {
            return Point::ZERO;
        }
        let axis = |coordinate: f32, start: f32, end: f32, limit: f32, offset: f32, edge: f32| {
            if limit <= 0.0 {
                return 0.0;
            }
            let edge = edge.min((end - start) * 0.5).max(1.0);
            let before = (coordinate - start) / edge;
            let after = (end - coordinate) / edge;
            let mut speed = if before < 1.0 {
                -AUTO_SCROLL_SPEED * (1.0 - before.clamp(0.0, 1.0))
            } else if after < 1.0 {
                AUTO_SCROLL_SPEED * (1.0 - after.clamp(0.0, 1.0))
            } else {
                0.0
            };
            if (speed < 0.0 && offset <= 0.0) || (speed > 0.0 && offset >= limit) {
                speed = 0.0;
            }
            speed
        };
        Point::new(
            axis(
                local.x,
                inner.origin.x,
                inner.right(),
                state.limit.width,
                state.offset.x,
                AUTO_SCROLL_EDGE,
            ),
            axis(
                local.y,
                inner.origin.y,
                inner.bottom(),
                state.limit.height,
                state.offset.y,
                AUTO_SCROLL_EDGE,
            ),
        )
    }

    pub(crate) fn advance_reorder_with(
        &mut self,
        resources: &mut UiResources,
        pointer: PointerId,
        position: Point,
    ) -> bool {
        self.advance_reorder_with_mode(resources, pointer, position, false)
    }

    pub(crate) fn advance_reorder_with_mode(
        &mut self,
        resources: &mut UiResources,
        pointer: PointerId,
        position: Point,
        force: bool,
    ) -> bool {
        let Some(state) = self.reorder.as_ref() else {
            return false;
        };
        if state.pointer != pointer {
            return false;
        }
        let start = state.start;
        let active = state.active;
        let touch = state.touch;
        if !active {
            if touch {
                if !force {
                    return false;
                }
            } else if (position.x - start.x).hypot(position.y - start.y) <= REORDER_SLOP {
                return false;
            }
        }
        let list = state.list;
        let from = state.from;
        let existing = state.indicator;
        let previous_rect = state.indicator_rect;
        let placement = self.reorder_target_placement(list, from, position);
        let auto_scroll = placement.map_or(Point::ZERO, |(target, _)| {
            self.reorder_auto_scroll(target, position)
        });
        let color = self
            .resolved
            .get(&list)
            .map_or(Color::from_rgba8(59, 130, 246, 255), |resolved| {
                resolved.style.focus_ring_color
            });
        let existing_valid = existing.filter(|id| self.document.contains(*id));
        let mut created = None;
        let mut removed = false;
        let mut changed = false;
        if let Some((_, placed)) = placement {
            if previous_rect != Some(placed.indicator) || existing_valid.is_none() {
                let style = reorder_indicator_style(placed.indicator, color);
                if let Some(id) = existing_valid {
                    self.document.set_style(id, style);
                } else {
                    created = Some(self.document.add_node(
                        self.document.root(),
                        Node::new_container(None).with_style(style),
                    ));
                }
                changed = true;
            }
        } else if let Some(id) = existing_valid {
            self.document.remove_node(id);
            removed = true;
            changed = true;
        }
        if let Some(state) = self.reorder.as_mut() {
            state.active = true;
            state.position = position;
            state.auto_scroll = auto_scroll;
            if let Some((target, placed)) = placement {
                state.target_list = target;
                state.target = Some(placed.target);
                state.indicator_rect = Some(placed.indicator);
                if let Some(id) = created {
                    state.indicator = Some(id);
                }
            } else {
                state.target_list = list;
                state.target = None;
                state.indicator_rect = None;
                if removed || existing_valid.is_none() {
                    state.indicator = None;
                }
            }
        }
        if changed {
            self.update_with(resources);
        }
        true
    }

    pub(crate) fn step_reorder_hold_with(
        &mut self,
        resources: &mut UiResources,
        elapsed_ms: f32,
    ) -> bool {
        let activate = {
            let Some(state) = self.reorder.as_mut() else {
                return false;
            };
            if state.active || !state.touch {
                return false;
            }
            state.hold_ms += elapsed_ms;
            if state.hold_ms < TOUCH_LONG_PRESS_MS {
                return false;
            }
            (state.pointer, state.position)
        };
        self.advance_reorder_with_mode(resources, activate.0, activate.1, true);
        true
    }

    fn reorder_placement(
        &self,
        list: NodeId,
        source_from: Option<usize>,
        point: Point,
    ) -> Option<ReorderPlacement> {
        let resolved = self.resolved.get(&list)?;
        let rect = *self.layout.rect(list)?;
        let transform = self.layout.transform(list);
        let local = transform.inverse().apply(point);
        let view = self.lists.get(&list)?;
        let count = view.keys.len();
        let inner = rect
            .inset(resolved.style.border_width)
            .inset(resolved.style.padding);
        if count == 0 {
            let vertical = self.document.node(list).list_columns().is_some()
                || resolved.style.direction == Direction::Column;
            let indicator_local = if vertical {
                Rect::new(
                    inner.origin.x,
                    inner.origin.y - REORDER_LINE * 0.5,
                    inner.size.width.max(REORDER_LINE),
                    REORDER_LINE,
                )
            } else {
                Rect::new(
                    inner.origin.x - REORDER_LINE * 0.5,
                    inner.origin.y,
                    REORDER_LINE,
                    inner.size.height.max(REORDER_LINE),
                )
            };
            return Some(ReorderPlacement {
                target: 0,
                indicator: transform.bounds(indicator_local),
            });
        }
        let target;
        let indicator_local;
        if let Some(columns) = self.document.node(list).list_columns() {
            let mut best: Option<(usize, f32, Rect)> = None;
            for (&index, &root) in &view.slots {
                let Some(slot) = self.layout.rect(root).copied() else {
                    continue;
                };
                if slot.contains(local) {
                    best = Some((index, 0.0, slot));
                    break;
                }
                let center = Point::new(
                    slot.origin.x + slot.size.width * 0.5,
                    slot.origin.y + slot.size.height * 0.5,
                );
                let distance = (center.x - local.x).powi(2) + (center.y - local.y).powi(2);
                if best.is_none_or(|(_, best_distance, _)| distance < best_distance) {
                    best = Some((index, distance, slot));
                }
            }
            let (index, _, slot) = best?;
            let _ = columns;
            target = index.min(count - 1);
            indicator_local = Rect::new(
                slot.origin.x - 1.0,
                slot.origin.y - 1.0,
                slot.size.width + 2.0,
                slot.size.height + 2.0,
            );
        } else {
            let vertical = resolved.style.direction == Direction::Column;
            let mut boundary = None;
            for (&index, &root) in &view.slots {
                let Some(slot) = self.layout.rect(root).copied() else {
                    continue;
                };
                let center = if vertical {
                    slot.origin.y + slot.size.height * 0.5
                } else {
                    slot.origin.x + slot.size.width * 0.5
                };
                let pointer_main = if vertical { local.y } else { local.x };
                if pointer_main < center {
                    boundary = Some(index);
                    break;
                }
            }
            let boundary = boundary
                .unwrap_or_else(|| view.slots.keys().next_back().map_or(0, |index| index + 1))
                .min(count);
            target = match source_from {
                Some(from) => {
                    let target = if from < boundary {
                        boundary.saturating_sub(1)
                    } else {
                        boundary
                    };
                    target.min(count - 1)
                }
                None => boundary.min(count),
            };
            let offset = self.layout.scroll_offset(list);
            if vertical {
                let y = if let Some(slot) = view
                    .slots
                    .get(&boundary)
                    .and_then(|root| self.layout.rect(*root))
                {
                    slot.origin.y
                } else if boundary > 0
                    && let Some(slot) = view
                        .slots
                        .get(&(boundary - 1))
                        .and_then(|root| self.layout.rect(*root))
                {
                    slot.bottom()
                } else {
                    inner.origin.y - offset.y
                };
                indicator_local = Rect::new(
                    inner.origin.x,
                    y - REORDER_LINE * 0.5,
                    inner.size.width.max(REORDER_LINE),
                    REORDER_LINE,
                );
            } else {
                let x = if let Some(slot) = view
                    .slots
                    .get(&boundary)
                    .and_then(|root| self.layout.rect(*root))
                {
                    slot.origin.x
                } else if boundary > 0
                    && let Some(slot) = view
                        .slots
                        .get(&(boundary - 1))
                        .and_then(|root| self.layout.rect(*root))
                {
                    slot.right()
                } else {
                    inner.origin.x - offset.x
                };
                indicator_local = Rect::new(
                    x - REORDER_LINE * 0.5,
                    inner.origin.y,
                    REORDER_LINE,
                    inner.size.height.max(REORDER_LINE),
                );
            }
        }
        Some(ReorderPlacement {
            target,
            indicator: transform.bounds(indicator_local),
        })
    }

    pub(crate) fn reorder_list_item_with(
        &mut self,
        resources: &mut UiResources,
        list: NodeId,
        from: usize,
        to: usize,
    ) -> bool {
        let path = self.list_data_path(list);
        let count = self.store.expect(&path).as_list().len();
        assert!(
            from < count,
            "reorder source index {from} lies within the list length {count}"
        );
        assert!(
            to < count,
            "reorder destination index {to} lies within the list length {count}"
        );
        if from == to {
            return false;
        }
        self.finish_edit_session();
        self.store.begin_transaction("Reorder");
        let changed = self.store.modify(&path, |slot| {
            let Value::List(items) = slot else {
                panic!("reorder expects a list at {path}, found {slot:?}");
            };
            let item = items.remove(from);
            items.insert(to, item);
        });
        if changed {
            self.events.push(UiEvent::Reorder {
                node: list,
                from,
                to,
            });
            self.update_with(resources);
            if let Some(action) = self.document.node(list).on_reorder().map(str::to_string) {
                self.invoke_action_with(resources, &action, Some(list));
            }
        }
        self.store.commit_transaction();
        changed
    }

    pub fn move_list_item(&mut self, list: NodeId, from: usize, to: usize) -> bool {
        self.with_resources(|ui, resources| ui.reorder_list_item_with(resources, list, from, to))
    }

    pub fn move_list_item_between(
        &mut self,
        from_list: NodeId,
        from: usize,
        to_list: NodeId,
        to: usize,
    ) -> bool {
        self.with_resources(|ui, resources| {
            ui.move_list_item_between_with(resources, from_list, from, to_list, to)
        })
    }

    pub(crate) fn move_list_item_between_with(
        &mut self,
        resources: &mut UiResources,
        from_list: NodeId,
        from: usize,
        to_list: NodeId,
        to: usize,
    ) -> bool {
        if from_list == to_list {
            return self.reorder_list_item_with(resources, from_list, from, to);
        }
        let from_path = self.list_data_path(from_list);
        let to_path = self.list_data_path(to_list);
        assert_ne!(
            from_path, to_path,
            "a cross-list move requires two distinct data lists"
        );
        assert!(
            !to_path.starts_with(&from_path),
            "a cross-list move cannot target a list inside the source list"
        );
        let from_count = self.store.expect(&from_path).as_list().len();
        let to_count = self.store.expect(&to_path).as_list().len();
        assert!(
            from < from_count,
            "move source index {from} lies within the source list length {from_count}"
        );
        assert!(
            to <= to_count,
            "move destination index {to} lies within the destination list length {to_count}"
        );
        let actions: Vec<(NodeId, String)> = [from_list, to_list]
            .into_iter()
            .filter_map(|list| {
                self.document
                    .node(list)
                    .on_reorder()
                    .map(|action| (list, action.to_string()))
            })
            .collect();
        self.finish_edit_session();
        self.store.begin_transaction("Move item");
        let mut moved = None;
        let mut changed = self.store.modify(&from_path, |slot| {
            let Value::List(items) = slot else {
                panic!("move expects a list at {from_path}, found {slot:?}");
            };
            moved = Some(items.remove(from));
        });
        if changed {
            let item = moved.take().expect("the source item moves");
            changed = self.store.modify(&to_path, |slot| {
                let Value::List(items) = slot else {
                    panic!("move expects a list at {to_path}, found {slot:?}");
                };
                assert!(
                    to <= items.len(),
                    "move destination index {to} exceeds destination list length {}",
                    items.len()
                );
                items.insert(to, item);
            });
        }
        if changed {
            self.events.push(UiEvent::MoveItem {
                from_list,
                from,
                to_list,
                to,
            });
            self.update_with(resources);
            for (list, action) in actions {
                self.invoke_action_with(resources, &action, Some(list));
            }
        }
        self.store.commit_transaction();
        changed
    }

    pub(crate) fn reorder_key_with(
        &mut self,
        resources: &mut UiResources,
        input: &KeyInput,
    ) -> bool {
        if input.state != KeyState::Pressed
            || !input.modifiers.alt
            || input.modifiers.control
            || input.modifiers.super_key
        {
            return false;
        }
        let Some(focused) = self.focused else {
            return false;
        };
        let Some((list, from)) = self.reorder_candidate_at(focused) else {
            return false;
        };
        let movement = match input.key {
            Key::Named(NamedKey::ArrowUp) => ReorderDirection::Up,
            Key::Named(NamedKey::ArrowDown) => ReorderDirection::Down,
            Key::Named(NamedKey::ArrowLeft) => ReorderDirection::Left,
            Key::Named(NamedKey::ArrowRight) => ReorderDirection::Right,
            _ => return false,
        };
        let count = self.list_item_count(list);
        let columns = self.document.node(list).list_columns();
        let direction = self
            .resolved
            .get(&list)
            .map_or(Direction::Column, |resolved| resolved.style.direction);
        let Some(to) = reorder_destination(count, from, columns, direction, movement) else {
            return false;
        };
        self.reorder_list_item_with(resources, list, from, to);
        true
    }

    pub(crate) fn finish_reorder_with(
        &mut self,
        resources: &mut UiResources,
        pointer: PointerId,
        position: Point,
        cancelled: bool,
    ) -> bool {
        let Some(state) = self.reorder.take() else {
            return false;
        };
        if state.pointer != pointer {
            self.reorder = Some(state);
            return false;
        }
        if !state.active {
            return false;
        }
        let list = state.list;
        let from = state.from;
        let mut removed = false;
        if let Some(id) = state.indicator
            && self.document.contains(id)
        {
            self.document.remove_node(id);
            removed = true;
        }
        let placement = if cancelled {
            None
        } else {
            self.reorder_target_placement(list, from, position)
        };
        let moved = match placement {
            Some((target_list, placed)) if target_list == list => {
                placed.target != from
                    && self.reorder_list_item_with(resources, list, from, placed.target)
            }
            Some((target_list, placed)) => {
                self.move_list_item_between_with(resources, list, from, target_list, placed.target)
            }
            None => false,
        };
        if !moved && removed {
            self.update_with(resources);
        }
        true
    }

    pub(crate) fn cancel_reorder_with(&mut self, resources: &mut UiResources) {
        if let Some(state) = self.reorder.take()
            && let Some(id) = state.indicator
            && self.document.contains(id)
        {
            self.document.remove_node(id);
            self.update_with(resources);
        }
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

    pub(crate) fn teardown_nested_lists(&mut self, root: NodeId) {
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

    pub(crate) fn clear_subtree_state(&mut self, nodes: &[NodeId]) {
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

fn reorder_indicator_style(rect: Rect, color: Color) -> Style {
    Style {
        display: Display::Flex,
        position: Position::Fixed,
        z_index: Some(REORDER_Z_INDEX),
        inset: Insets {
            left: Dimension::Length(rect.origin.x),
            top: Dimension::Length(rect.origin.y),
            ..Insets::default()
        },
        width: Dimension::Length(rect.size.width.max(1.0)),
        height: Dimension::Length(rect.size.height.max(1.0)),
        background: Background::solid(color),
        radius: Corners::all(1.0),
        pointer: false,
        ..Style::default()
    }
}
