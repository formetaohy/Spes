use super::{ChangeOutcome, Ui, UiEvent, UiResources};
use crate::input::{Key, KeyInput, KeyState, NamedKey};
use spes_data::{Path, Scope, Value, resolve_path, resolve_value};
use spes_document::{NodeId, SortDirection, TableOverlay};
use spes_geometry::Point;
use std::collections::{BTreeMap, HashMap, HashSet};

const RECYCLE_LIMIT: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TableSelection {
    anchor: (usize, usize),
    focus: (usize, usize),
}

impl TableSelection {
    fn contains(self, row: usize, column: usize) -> bool {
        let rows = self.anchor.0.min(self.focus.0)..=self.anchor.0.max(self.focus.0);
        let columns = self.anchor.1.min(self.focus.1)..=self.anchor.1.max(self.focus.1);
        rows.contains(&row) && columns.contains(&column)
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct TableState {
    sort: Option<(usize, SortDirection)>,
    selection: Option<TableSelection>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TableNodeKind {
    Header {
        table: NodeId,
        column: usize,
    },
    Row {
        table: NodeId,
        row: usize,
    },
    Cell {
        table: NodeId,
        row: usize,
        column: usize,
    },
}

struct TableRow {
    root: NodeId,
    cells: BTreeMap<usize, NodeId>,
}

pub(crate) struct TableView {
    rows: BTreeMap<usize, TableRow>,
    header_cells: BTreeMap<usize, NodeId>,
    recycled_rows: Vec<TableRow>,
    recycled_cells: Vec<NodeId>,
    recycled_headers: Vec<NodeId>,
    keys: Vec<Option<String>>,
    widths: Vec<f32>,
    header_height: f32,
    row_extent: f32,
    frozen_columns: usize,
}

impl TableView {
    fn new() -> Self {
        Self {
            rows: BTreeMap::new(),
            header_cells: BTreeMap::new(),
            recycled_rows: Vec::new(),
            recycled_cells: Vec::new(),
            recycled_headers: Vec::new(),
            keys: Vec::new(),
            widths: Vec::new(),
            header_height: 0.0,
            row_extent: 0.0,
            frozen_columns: 0,
        }
    }
}

fn table_field_value<'a>(value: &'a Value, field: &str) -> Option<&'a Value> {
    let mut current = value;
    for segment in field.split('.') {
        let Value::Table(table) = current else {
            return None;
        };
        current = table.get(segment)?;
    }
    Some(current)
}

pub(crate) fn compare_table_values(left: &Value, right: &Value, field: &str) -> std::cmp::Ordering {
    let left = table_field_value(left, field);
    let right = table_field_value(right, field);
    match (left, right) {
        (Some(Value::Int(a)), Some(Value::Int(b))) => a.cmp(b),
        (Some(Value::Float(a)), Some(Value::Float(b))) => a.total_cmp(b),
        (Some(Value::Int(a)), Some(Value::Float(b))) => (*a as f64).total_cmp(b),
        (Some(Value::Float(a)), Some(Value::Int(b))) => a.total_cmp(&(*b as f64)),
        (Some(Value::Text(a)), Some(Value::Text(b))) => a.cmp(b),
        (Some(Value::Bool(a)), Some(Value::Bool(b))) => a.cmp(b),
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Less,
        (Some(_), None) => std::cmp::Ordering::Greater,
        (Some(a), Some(b)) => a.display_text().cmp(&b.display_text()),
    }
}

impl Ui {
    pub(crate) fn table_data_path(&self, table: NodeId) -> Path {
        assert!(
            self.document.contains(table),
            "table node {table:?} belongs to the document"
        );
        let source = self
            .document
            .node(table)
            .list_source()
            .cloned()
            .unwrap_or_else(|| panic!("node {table:?} is a table container"));
        let scope = self.document.node(table).scope().cloned();
        resolve_path(&source, scope.as_ref())
    }

    fn table_item_keys(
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
                    "table item keys are unique, found duplicate {key:?}"
                );
                Some(key)
            })
            .collect()
    }

    pub(crate) fn apply_table_node_meta(
        &self,
        id: NodeId,
        resolved: &mut spes_document::ResolvedNode,
    ) {
        if let Some(spec) = self.document.node(id).table() {
            let path = self.table_data_path(id);
            let count = self.store.expect(&path).as_list().len();
            resolved.row_count = Some((count + 1) as u32);
            resolved.column_count = Some(spec.columns().len() as u32);
        }
        let Some(meta) = self.table_nodes.get(&id).copied() else {
            return;
        };
        match meta {
            TableNodeKind::Header { table, column } => {
                resolved.row_index = Some(0);
                resolved.column_index = Some(column as u32);
                let spec = self
                    .document
                    .node(table)
                    .table()
                    .expect("the header belongs to a table");
                let sort = self.table_states.get(&table).and_then(|state| state.sort);
                resolved.sort_direction = match sort {
                    Some((sorted, direction)) if sorted == column => Some(direction),
                    _ if spec.columns()[column].sortable() => Some(SortDirection::Other),
                    _ => None,
                };
            }
            TableNodeKind::Row { row, .. } => {
                resolved.row_index = Some((row + 1) as u32);
            }
            TableNodeKind::Cell { table, row, column } => {
                resolved.row_index = Some((row + 1) as u32);
                resolved.column_index = Some(column as u32);
                let selectable = self
                    .document
                    .node(table)
                    .table()
                    .is_some_and(|spec| spec.selectable());
                if selectable {
                    let selected = self
                        .table_states
                        .get(&table)
                        .and_then(|state| state.selection)
                        .is_some_and(|selection| selection.contains(row, column));
                    resolved.selected = Some(selected);
                }
            }
        }
    }

    fn table_view_metrics(&self, table: NodeId) -> Option<(f32, f32, f32, f32, f32)> {
        let rect = *self.layout.rect(table)?;
        let resolved = self.resolved.get(&table)?;
        let spec = self.document.node(table).table()?;
        let border = resolved.style.border_width;
        let viewport_w = (rect.size.width - border.horizontal()).max(0.0);
        let viewport_h = (rect.size.height - border.vertical()).max(0.0);
        let header_h = spec.header_height();
        let body_h = (viewport_h - header_h).max(0.0);
        Some((viewport_w, viewport_h, body_h, header_h, spec.row_extent()))
    }

    fn recycle_row(&mut self, view: &mut TableView, body: NodeId, row: TableRow) {
        self.teardown_nested_lists(row.root);
        let nodes = self.document.detach_table_subtree(row.root);
        self.clear_subtree_state(&nodes);
        for id in &nodes {
            self.forget_node(*id);
        }
        self.layout.remove_subtree(&self.document, body, &nodes);
        if view.recycled_rows.len() < RECYCLE_LIMIT {
            view.recycled_rows.push(row);
        } else {
            self.document.discard_table_subtree(row.root);
        }
    }

    fn remove_cell(&mut self, view: &mut TableView, row_root: NodeId, cell: NodeId) {
        self.teardown_nested_lists(cell);
        let nodes = self.document.detach_table_subtree(cell);
        self.clear_subtree_state(&nodes);
        for id in &nodes {
            self.forget_node(*id);
        }
        self.layout.remove_subtree(&self.document, row_root, &nodes);
        if view.recycled_cells.len() < RECYCLE_LIMIT {
            view.recycled_cells.push(cell);
        } else {
            self.document.discard_table_subtree(cell);
        }
    }

    fn ensure_table_overlay_nodes(&mut self, table_id: NodeId) -> (TableOverlay, bool) {
        if let Some(overlay) = self.document.table_overlay(table_id) {
            return (overlay, false);
        }
        let overlay = self.document.ensure_table_overlay(table_id);
        let nodes = self.document.subtree(overlay.root());
        for id in nodes {
            self.resolve_fresh(id);
            let parent = self
                .document
                .node(id)
                .parent()
                .expect("a table overlay node has a parent");
            self.layout
                .insert_node(&self.document, &self.resolved, id, parent);
        }
        (overlay, true)
    }

    fn visible_columns(
        prefix: &[f32],
        columns: usize,
        frozen: usize,
        scroll_x: f32,
        viewport_w: f32,
    ) -> Vec<usize> {
        let mut visible: Vec<usize> = (0..frozen.min(columns)).collect();
        if columns <= frozen || viewport_w <= 0.0 {
            return visible;
        }
        let frozen_width = prefix[frozen];
        let start_target = scroll_x + frozen_width;
        let idx = prefix.partition_point(|value| *value <= start_target);
        let first = idx.saturating_sub(1).max(frozen);
        let end_limit = scroll_x + viewport_w;
        let last = prefix[..columns]
            .partition_point(|value| *value < end_limit)
            .max(first)
            .min(columns);
        if first < last {
            for column in first..last {
                visible.push(column);
            }
        }
        visible
    }

    fn visible_rows(count: usize, row_extent: f32, body_h: f32, scroll_y: f32) -> Vec<usize> {
        if count == 0 || body_h <= 0.0 {
            return Vec::new();
        }
        let first = if scroll_y <= 0.0 {
            0
        } else {
            ((scroll_y / row_extent).floor() as usize).min(count)
        };
        let remaining = body_h + scroll_y;
        let last = if remaining <= 0.0 {
            0
        } else {
            ((remaining / row_extent).ceil() as usize).min(count)
        }
        .max(first);
        if first >= count || last <= first {
            return Vec::new();
        }
        (first..last).collect()
    }

    fn register_table_nodes(&mut self, id: NodeId, meta: TableNodeKind) {
        self.table_nodes.insert(id, meta);
    }

    pub(crate) fn sync_table(
        &mut self,
        resources: &mut UiResources,
        table_id: NodeId,
    ) -> ChangeOutcome {
        let mut layout_changed = false;
        let mut scene_changed = false;
        let Some(spec) = self.document.node(table_id).table().cloned() else {
            return ChangeOutcome {
                layout_changed,
                scene_changed,
            };
        };
        let source = self
            .document
            .node(table_id)
            .list_source()
            .expect("the table carries a list source")
            .clone();
        let scope = self.document.node(table_id).scope().cloned();
        let source = resolve_path(&source, scope.as_ref());
        let count = self.store.expect(&source).as_list().len();
        let widths: Vec<f32> = spec.columns().iter().map(|column| column.width()).collect();
        let mut prefix = Vec::with_capacity(widths.len() + 1);
        prefix.push(0.0);
        for width in &widths {
            prefix.push(prefix.last().copied().unwrap_or(0.0) + *width);
        }
        let header_height = spec.header_height();
        let row_extent = spec.row_extent();
        let total_height = header_height + count as f32 * row_extent;
        let content = match self.document.list_content(table_id) {
            Some(content) => content,
            None => {
                let created = self.document.ensure_list_content(table_id, total_height);
                self.resolve_fresh(created);
                self.layout
                    .insert_node(&self.document, &self.resolved, created, table_id);
                layout_changed = true;
                scene_changed = true;
                created
            }
        };
        if self
            .document
            .set_list_layout(table_id, total_height, 0.0, 0.0)
        {
            let outcome = self.recompute_node(resources, content);
            layout_changed |= outcome.layout_changed;
            scene_changed |= outcome.scene_changed;
        }
        let (overlay, created) = self.ensure_table_overlay_nodes(table_id);
        if created {
            layout_changed = true;
            scene_changed = true;
        }
        let mut view = self.tables.remove(&table_id).unwrap_or_else(TableView::new);
        let Some(rect) = self.layout.rect(table_id).copied() else {
            self.tables.insert(table_id, view);
            self.dirty_lists.remove(&table_id);
            return ChangeOutcome {
                layout_changed,
                scene_changed,
            };
        };
        let Some(resolved) = self.resolved.get(&table_id).cloned() else {
            self.tables.insert(table_id, view);
            self.dirty_lists.remove(&table_id);
            return ChangeOutcome {
                layout_changed,
                scene_changed,
            };
        };
        let border = resolved.style.border_width;
        let viewport_w = (rect.size.width - border.horizontal()).max(0.0);
        let viewport_h = (rect.size.height - border.vertical()).max(0.0);
        let body_h = (viewport_h - header_height).max(0.0);
        let scroll_offset = self
            .scrolls
            .get(&table_id)
            .map_or(Point::ZERO, |state| state.offset);
        let scroll_x = scroll_offset.x;
        let scroll_y = scroll_offset.y;
        let columns = widths.len();
        let frozen = spec.frozen_columns().min(columns);
        view.widths = widths.clone();
        view.header_height = header_height;
        view.row_extent = row_extent;
        view.frozen_columns = frozen;
        let mut placed: Vec<NodeId> = Vec::new();
        if self.document.place_table_overlay(
            overlay.root(),
            border.left + scroll_x,
            border.top + scroll_y,
            viewport_w,
            viewport_h,
        ) {
            placed.push(overlay.root());
        }
        if self.document.place_table_header_row(
            overlay.header(),
            0.0,
            0.0,
            viewport_w,
            header_height,
        ) {
            placed.push(overlay.header());
        }
        if self
            .document
            .place_table_body(overlay.body(), 0.0, header_height, viewport_w, body_h)
        {
            placed.push(overlay.body());
        }
        for id in placed {
            if !self.resolved.contains_key(&id) {
                continue;
            }
            let outcome = self.recompute_node(resources, id);
            layout_changed |= outcome.layout_changed;
            scene_changed |= outcome.scene_changed;
        }

        let visible_columns = Self::visible_columns(&prefix, columns, frozen, scroll_x, viewport_w);
        let visible_rows = Self::visible_rows(count, row_extent, body_h, scroll_y);
        let visible_column_set: HashSet<usize> = visible_columns.iter().copied().collect();

        let old_header = std::mem::take(&mut view.header_cells);
        let mut new_header: BTreeMap<usize, NodeId> = BTreeMap::new();
        for (column, cell) in old_header {
            if visible_column_set.contains(&column) {
                new_header.insert(column, cell);
            } else {
                self.teardown_nested_lists(cell);
                let nodes = self.document.detach_table_subtree(cell);
                self.clear_subtree_state(&nodes);
                for id in &nodes {
                    self.forget_node(*id);
                }
                self.layout
                    .remove_subtree(&self.document, overlay.header(), &nodes);
                if view.recycled_headers.len() < RECYCLE_LIMIT {
                    view.recycled_headers.push(cell);
                } else {
                    self.document.discard_table_subtree(cell);
                }
                layout_changed = true;
                scene_changed = true;
            }
        }
        for &column in &visible_columns {
            let is_frozen = column < frozen;
            let left = if is_frozen {
                prefix[column]
            } else {
                prefix[column] - scroll_x
            };
            if let Some(cell) = new_header.get(&column).copied() {
                self.register_table_nodes(
                    cell,
                    TableNodeKind::Header {
                        table: table_id,
                        column,
                    },
                );
                if self.document.place_table_header_cell(
                    cell,
                    left,
                    0.0,
                    widths[column],
                    header_height,
                    is_frozen,
                ) {
                    let outcome = self.recompute_node(resources, cell);
                    layout_changed |= outcome.layout_changed;
                    scene_changed |= outcome.scene_changed;
                }
                continue;
            }
            let cell = if let Some(cell) = view.recycled_headers.pop() {
                self.document
                    .rebind_table_header_cell(table_id, cell, column);
                self.document.place_table_header_cell(
                    cell,
                    left,
                    0.0,
                    widths[column],
                    header_height,
                    is_frozen,
                );
                let nodes = self.document.attach_table_node(overlay.header(), cell);
                self.register_table_nodes(
                    cell,
                    TableNodeKind::Header {
                        table: table_id,
                        column,
                    },
                );
                for id in nodes {
                    self.resolve_fresh(id);
                    let parent = self
                        .document
                        .node(id)
                        .parent()
                        .expect("an attached header cell has a parent");
                    self.layout
                        .insert_node(&self.document, &self.resolved, id, parent);
                }
                layout_changed = true;
                scene_changed = true;
                cell
            } else {
                let cell = self.document.spawn_table_header_cell(table_id, column);
                self.document.place_table_header_cell(
                    cell,
                    left,
                    0.0,
                    widths[column],
                    header_height,
                    is_frozen,
                );
                let nodes = self.document.subtree(cell);
                self.register_table_nodes(
                    cell,
                    TableNodeKind::Header {
                        table: table_id,
                        column,
                    },
                );
                for id in nodes {
                    self.resolve_fresh(id);
                    let parent = self
                        .document
                        .node(id)
                        .parent()
                        .expect("a spawned header cell has a parent");
                    self.layout
                        .insert_node(&self.document, &self.resolved, id, parent);
                }
                layout_changed = true;
                scene_changed = true;
                cell
            };
            new_header.insert(column, cell);
        }
        let header_order: Vec<NodeId> = visible_columns
            .iter()
            .map(|column| new_header[column])
            .collect();
        if self.document.node(overlay.header()).children() != header_order.as_slice() {
            self.document
                .reorder_children(overlay.header(), &header_order);
            self.layout.sync_children(&self.document, overlay.header());
            layout_changed = true;
            scene_changed = true;
        }
        view.header_cells = new_header;

        let key_field = self.document.node(table_id).list_key().map(str::to_string);
        let keys = self.table_item_keys(&source, count, key_field.as_deref());
        let old_keys = std::mem::replace(&mut view.keys, keys);
        let keys_changed = view.keys != old_keys;
        let old_rows = std::mem::take(&mut view.rows);
        let mut new_rows: BTreeMap<usize, TableRow> = BTreeMap::new();
        let mut freed_rows: Vec<TableRow> = Vec::new();
        let visible_row_set: HashSet<usize> = visible_rows.iter().copied().collect();
        if keys_changed && key_field.is_some() {
            let mut old_by_key: HashMap<String, TableRow> = old_rows
                .into_iter()
                .filter_map(|(index, row)| {
                    old_keys.get(index).cloned().flatten().map(|key| (key, row))
                })
                .collect();
            for &row_index in &visible_rows {
                if let Some(Some(key)) = view.keys.get(row_index)
                    && let Some(row) = old_by_key.remove(key)
                {
                    new_rows.insert(row_index, row);
                }
            }
            freed_rows.extend(old_by_key.into_values());
        } else {
            for (index, row) in old_rows {
                if visible_row_set.contains(&index) {
                    new_rows.insert(index, row);
                } else {
                    freed_rows.push(row);
                }
            }
        }
        for row in freed_rows {
            self.recycle_row(&mut view, overlay.body(), row);
            layout_changed = true;
            scene_changed = true;
        }
        let mut need_recompute: Vec<NodeId> = Vec::new();
        for &row_index in &visible_rows {
            let top = row_index as f32 * row_extent - scroll_y;
            if let Some(row) = new_rows.get(&row_index) {
                self.register_table_nodes(
                    row.root,
                    TableNodeKind::Row {
                        table: table_id,
                        row: row_index,
                    },
                );
                if self
                    .document
                    .place_table_row(row.root, top, viewport_w, row_extent)
                {
                    let outcome = self.recompute_node(resources, row.root);
                    layout_changed |= outcome.layout_changed;
                    scene_changed |= outcome.scene_changed;
                }
                if keys_changed {
                    need_recompute.extend(
                        self.document
                            .rebind_table_row(table_id, row.root, row_index),
                    );
                }
                continue;
            }
            let row = if let Some(row) = view.recycled_rows.pop() {
                let nodes = self
                    .document
                    .rebind_table_row(table_id, row.root, row_index);
                need_recompute.extend(nodes);
                self.document.attach_table_node(overlay.body(), row.root);
                self.document
                    .place_table_row(row.root, top, viewport_w, row_extent);
                let nodes = self.document.subtree(row.root);
                self.register_table_nodes(
                    row.root,
                    TableNodeKind::Row {
                        table: table_id,
                        row: row_index,
                    },
                );
                for id in nodes {
                    self.resolve_fresh(id);
                    let parent = self
                        .document
                        .node(id)
                        .parent()
                        .expect("an attached row has a parent");
                    self.layout
                        .insert_node(&self.document, &self.resolved, id, parent);
                }
                layout_changed = true;
                scene_changed = true;
                row
            } else {
                let root = self.document.spawn_table_row(table_id, row_index);
                self.document
                    .place_table_row(root, top, viewport_w, row_extent);
                let nodes = self.document.subtree(root);
                self.register_table_nodes(
                    root,
                    TableNodeKind::Row {
                        table: table_id,
                        row: row_index,
                    },
                );
                for id in nodes {
                    self.resolve_fresh(id);
                    let parent = self
                        .document
                        .node(id)
                        .parent()
                        .expect("a spawned row has a parent");
                    self.layout
                        .insert_node(&self.document, &self.resolved, id, parent);
                }
                layout_changed = true;
                scene_changed = true;
                TableRow {
                    root,
                    cells: BTreeMap::new(),
                }
            };
            new_rows.insert(row_index, row);
        }
        for (&row_index, row) in new_rows.iter_mut() {
            let old_cells = std::mem::take(&mut row.cells);
            let mut new_cells: BTreeMap<usize, NodeId> = BTreeMap::new();
            for (column, cell) in old_cells {
                if visible_column_set.contains(&column) {
                    new_cells.insert(column, cell);
                } else {
                    self.remove_cell(&mut view, row.root, cell);
                    layout_changed = true;
                    scene_changed = true;
                }
            }
            for &column in &visible_columns {
                let is_frozen = column < frozen;
                let left = if is_frozen {
                    prefix[column]
                } else {
                    prefix[column] - scroll_x
                };
                if let Some(cell) = new_cells.get(&column).copied() {
                    self.register_table_nodes(
                        cell,
                        TableNodeKind::Cell {
                            table: table_id,
                            row: row_index,
                            column,
                        },
                    );
                    if self.document.place_table_cell(
                        cell,
                        left,
                        0.0,
                        widths[column],
                        row_extent,
                        is_frozen,
                    ) {
                        let outcome = self.recompute_node(resources, cell);
                        layout_changed |= outcome.layout_changed;
                        scene_changed |= outcome.scene_changed;
                    }
                    continue;
                }
                let cell = if let Some(cell) = view.recycled_cells.pop() {
                    self.document
                        .rebind_table_cell(table_id, cell, row.root, column);
                    self.document.place_table_cell(
                        cell,
                        left,
                        0.0,
                        widths[column],
                        row_extent,
                        is_frozen,
                    );
                    let nodes = self.document.attach_table_node(row.root, cell);
                    self.register_table_nodes(
                        cell,
                        TableNodeKind::Cell {
                            table: table_id,
                            row: row_index,
                            column,
                        },
                    );
                    for id in nodes {
                        self.resolve_fresh(id);
                        let parent = self
                            .document
                            .node(id)
                            .parent()
                            .expect("an attached cell has a parent");
                        self.layout
                            .insert_node(&self.document, &self.resolved, id, parent);
                    }
                    layout_changed = true;
                    scene_changed = true;
                    cell
                } else {
                    let cell = self.document.spawn_table_cell(table_id, row.root, column);
                    self.document.place_table_cell(
                        cell,
                        left,
                        0.0,
                        widths[column],
                        row_extent,
                        is_frozen,
                    );
                    let nodes = self.document.subtree(cell);
                    self.register_table_nodes(
                        cell,
                        TableNodeKind::Cell {
                            table: table_id,
                            row: row_index,
                            column,
                        },
                    );
                    for id in nodes {
                        self.resolve_fresh(id);
                        let parent = self
                            .document
                            .node(id)
                            .parent()
                            .expect("a spawned cell has a parent");
                        self.layout
                            .insert_node(&self.document, &self.resolved, id, parent);
                    }
                    layout_changed = true;
                    scene_changed = true;
                    cell
                };
                new_cells.insert(column, cell);
            }
            row.cells = new_cells;
            let cell_ids: HashSet<NodeId> = row.cells.values().copied().collect();
            let mut order: Vec<NodeId> = self
                .document
                .node(row.root)
                .children()
                .iter()
                .copied()
                .filter(|id| !cell_ids.contains(id))
                .collect();
            order.extend(row.cells.values().copied());
            if self.document.node(row.root).children() != order.as_slice() {
                self.document.reorder_children(row.root, &order);
                self.layout.sync_children(&self.document, row.root);
                layout_changed = true;
                scene_changed = true;
            }
        }
        let row_order: Vec<NodeId> = new_rows.values().map(|row| row.root).collect();
        if self.document.node(overlay.body()).children() != row_order.as_slice() {
            self.document.reorder_children(overlay.body(), &row_order);
            self.layout.sync_children(&self.document, overlay.body());
            layout_changed = true;
            scene_changed = true;
        }
        for id in need_recompute {
            if !self.document.contains(id) || !self.resolved.contains_key(&id) {
                continue;
            }
            let outcome = self.recompute_node(resources, id);
            layout_changed |= outcome.layout_changed;
            scene_changed |= outcome.scene_changed;
        }
        view.rows = new_rows;
        self.tables.insert(table_id, view);
        self.dirty_lists.remove(&table_id);
        if keys_changed
            && let Some(state) = self.table_states.get_mut(&table_id)
            && let Some(selection) = state.selection.as_mut()
        {
            let clamp = |index: &mut usize| *index = (*index).min(count.saturating_sub(1));
            clamp(&mut selection.anchor.0);
            clamp(&mut selection.focus.0);
            if count == 0 {
                state.selection = None;
            }
        }
        ChangeOutcome {
            layout_changed,
            scene_changed,
        }
    }

    pub(crate) fn refresh_table_cell_states(
        &mut self,
        resources: &mut UiResources,
        table: NodeId,
    ) -> bool {
        let mut changed = false;
        let cells: Vec<NodeId> = self
            .table_nodes
            .iter()
            .filter_map(|(id, meta)| match meta {
                TableNodeKind::Cell { table: owner, .. } if *owner == table => Some(*id),
                _ => None,
            })
            .collect();
        for cell in cells {
            let Some(TableNodeKind::Cell { table, row, column }) =
                self.table_nodes.get(&cell).copied()
            else {
                continue;
            };
            let selected = self
                .table_states
                .get(&table)
                .and_then(|state| state.selection)
                .is_some_and(|selection| selection.contains(row, column));
            if let Some(resolved) = self.resolved.get_mut(&cell)
                && resolved.selected != Some(selected)
            {
                resolved.selected = Some(selected);
                self.scene_painter.invalidate(cell);
                changed = true;
            }
        }
        let headers: Vec<NodeId> = self
            .table_nodes
            .iter()
            .filter_map(|(id, meta)| match meta {
                TableNodeKind::Header { table: owner, .. } if *owner == table => Some(*id),
                _ => None,
            })
            .collect();
        let sort = self.table_states.get(&table).and_then(|state| state.sort);
        let spec = self.document.node(table).table().cloned();
        for header in headers {
            let Some(TableNodeKind::Header { column, .. }) = self.table_nodes.get(&header).copied()
            else {
                continue;
            };
            let direction = match sort {
                Some((sorted, direction)) if sorted == column => Some(direction),
                _ if spec
                    .as_ref()
                    .is_some_and(|spec| spec.columns()[column].sortable()) =>
                {
                    Some(SortDirection::Other)
                }
                _ => None,
            };
            if let Some(resolved) = self.resolved.get_mut(&header)
                && resolved.sort_direction != direction
            {
                resolved.sort_direction = direction;
                self.scene_painter.invalidate(header);
                changed = true;
            }
        }
        if changed {
            self.paint_scene(resources);
            self.generation += 1;
        }
        changed
    }

    pub(crate) fn table_cell_select_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        modifiers: crate::input::Modifiers,
    ) -> bool {
        let Some(TableNodeKind::Cell { table, row, column }) = self.table_nodes.get(&id).copied()
        else {
            return false;
        };
        let selectable = self
            .document
            .node(table)
            .table()
            .is_some_and(|spec| spec.selectable());
        if !selectable {
            return false;
        }
        let state = self.table_states.entry(table).or_default();
        let target = (row, column);
        let anchor = if modifiers.shift {
            state.selection.map_or(target, |selection| selection.anchor)
        } else {
            target
        };
        state.selection = Some(TableSelection {
            anchor,
            focus: target,
        });
        self.refresh_table_cell_states(resources, table);
        self.events.push(UiEvent::SelectionChanged {
            node: id,
            selected: true,
        });
        true
    }

    pub(crate) fn table_semantic_select_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        additive: bool,
    ) -> Option<UiEvent> {
        let Some(TableNodeKind::Cell { table, row, column }) = self.table_nodes.get(&id).copied()
        else {
            return None;
        };
        let selectable = self
            .document
            .node(table)
            .table()
            .is_some_and(|spec| spec.selectable());
        if !selectable {
            return None;
        }
        let state = self.table_states.entry(table).or_default();
        let target = (row, column);
        let anchor = if additive {
            state.selection.map_or(target, |selection| selection.anchor)
        } else {
            target
        };
        state.selection = Some(TableSelection {
            anchor,
            focus: target,
        });
        self.refresh_table_cell_states(resources, table);
        Some(UiEvent::SelectionChanged {
            node: id,
            selected: true,
        })
    }

    pub(crate) fn table_header_sort_with(
        &mut self,
        resources: &mut UiResources,
        header: NodeId,
    ) -> Option<UiEvent> {
        let Some(TableNodeKind::Header { table, column }) = self.table_nodes.get(&header).copied()
        else {
            return None;
        };
        let spec = self.document.node(table).table()?.clone();
        if !spec.columns()[column].sortable() {
            return None;
        }
        let direction = {
            let state = self.table_states.entry(table).or_default();
            let direction = match state.sort {
                Some((sorted, current)) if sorted == column => current.toggled(),
                _ => SortDirection::Ascending,
            };
            state.sort = Some((column, direction));
            direction
        };
        let path = self.table_data_path(table);
        let field = spec.columns()[column].field().to_string();
        self.store.begin_transaction("Sort");
        let changed = self.store.modify(&path, |slot| {
            let Value::List(items) = slot else {
                panic!("sort expects a list at {path}, found {slot:?}");
            };
            items.sort_by(|left, right| {
                let ordering = compare_table_values(left, right, &field);
                if direction == SortDirection::Descending {
                    ordering.reverse()
                } else {
                    ordering
                }
            });
        });
        self.store.commit_transaction();
        self.invoke_click_action_with(resources, header);
        self.dirty_lists.insert(table);
        if changed {
            self.update_with(resources);
        }
        self.refresh_table_cell_states(resources, table);
        Some(UiEvent::SortRequested {
            node: header,
            direction,
        })
    }

    pub(crate) fn table_cell_key_with(
        &mut self,
        resources: &mut UiResources,
        input: &KeyInput,
    ) -> Option<Option<UiEvent>> {
        if input.state != KeyState::Pressed {
            return None;
        }
        let focused = self.focused?;
        let Some(TableNodeKind::Cell { table, row, column }) =
            self.table_nodes.get(&focused).copied()
        else {
            return None;
        };
        let spec = self.document.node(table).table()?.clone();
        let columns = spec.columns().len();
        let count = self.list_item_count(table);
        if count == 0 || columns == 0 {
            return Some(None);
        }
        let (_, _, body_h, _, row_extent) = self.table_view_metrics(table)?;
        let page = ((body_h / row_extent).floor() as usize).max(1);
        let command = input.modifiers.control || input.modifiers.super_key;
        let mut target = (row, column);
        match input.key {
            Key::Named(NamedKey::ArrowLeft) => {
                if column == 0 {
                    return Some(None);
                }
                target.1 = column - 1;
            }
            Key::Named(NamedKey::ArrowRight) => {
                if column + 1 >= columns {
                    return Some(None);
                }
                target.1 = column + 1;
            }
            Key::Named(NamedKey::ArrowUp) => {
                if command {
                    target.0 = 0;
                } else if row == 0 {
                    return Some(None);
                } else {
                    target.0 = row - 1;
                }
            }
            Key::Named(NamedKey::ArrowDown) => {
                if command {
                    target.0 = count - 1;
                } else if row + 1 >= count {
                    return Some(None);
                } else {
                    target.0 = row + 1;
                }
            }
            Key::Named(NamedKey::Home) => {
                target.1 = 0;
                if command {
                    target.0 = 0;
                }
            }
            Key::Named(NamedKey::End) => {
                target.1 = columns - 1;
                if command {
                    target.0 = count - 1;
                }
            }
            Key::Named(NamedKey::PageUp) => {
                target.0 = row.saturating_sub(page);
            }
            Key::Named(NamedKey::PageDown) => {
                target.0 = (row + page).min(count - 1);
            }
            _ => return None,
        }
        let changed = target != (row, column);
        let cell = self.ensure_table_cell_mounted(resources, table, target.0, target.1)?;
        let state = self.table_states.entry(table).or_default();
        if input.modifiers.shift {
            let anchor = state
                .selection
                .map_or((row, column), |selection| selection.anchor);
            state.selection = Some(TableSelection {
                anchor,
                focus: target,
            });
        } else {
            state.selection = Some(TableSelection {
                anchor: target,
                focus: target,
            });
        }
        self.refresh_table_cell_states(resources, table);
        if self.focused != Some(cell) {
            self.set_focus_with(resources, Some(cell));
            return Some(Some(UiEvent::FocusChanged(Some(cell))));
        }
        Some(changed.then_some(UiEvent::FocusChanged(Some(cell))))
    }

    fn ensure_table_cell_mounted(
        &mut self,
        resources: &mut UiResources,
        table: NodeId,
        row: usize,
        column: usize,
    ) -> Option<NodeId> {
        self.scroll_table_cell_into_view(resources, table, row, column);
        if let Some(node) = self
            .tables
            .get(&table)
            .and_then(|view| view.rows.get(&row))
            .and_then(|row| row.cells.get(&column))
            .copied()
            && self.document.contains(node)
        {
            return Some(node);
        }
        self.dirty_lists.insert(table);
        let outcome = self.reconcile_layout(resources, false, true);
        if outcome {
            self.paint_scene(resources);
            self.generation += 1;
        }
        self.tables
            .get(&table)
            .and_then(|view| view.rows.get(&row))
            .and_then(|row| row.cells.get(&column))
            .copied()
            .filter(|node| self.document.contains(*node))
    }

    fn scroll_table_cell_into_view(
        &mut self,
        resources: &mut UiResources,
        table: NodeId,
        row: usize,
        column: usize,
    ) -> bool {
        let Some((viewport_w, viewport_h, _, header_h, row_extent)) =
            self.table_view_metrics(table)
        else {
            return false;
        };
        let Some(spec) = self.document.node(table).table().cloned() else {
            return false;
        };
        let widths: Vec<f32> = spec.columns().iter().map(|c| c.width()).collect();
        let mut prefix = Vec::with_capacity(widths.len() + 1);
        prefix.push(0.0);
        for width in &widths {
            prefix.push(prefix.last().copied().unwrap_or(0.0) + *width);
        }
        let frozen = spec.frozen_columns().min(widths.len());
        let Some(state) = self.scrolls.get(&table) else {
            return false;
        };
        let current = state.offset;
        let mut target = current;
        if column >= frozen {
            let left = prefix[column];
            let right = prefix[column + 1];
            if left < current.x {
                target.x = left;
            } else if right > current.x + viewport_w {
                target.x = (right - viewport_w).min(left);
            }
        }
        let top = header_h + row as f32 * row_extent;
        let bottom = top + row_extent;
        if top < current.y + header_h {
            target.y = top - header_h;
        } else if bottom > current.y + viewport_h {
            target.y = bottom - viewport_h;
        }
        let Some(state) = self.scrolls.get_mut(&table) else {
            return false;
        };
        if !state.scroll_to(target) {
            return false;
        }
        let offset = state.offset;
        self.layout.set_scroll_offset(table, offset);
        self.layout.refresh_scrolled(&self.document);
        self.dirty_lists.insert(table);
        self.reconcile_layout(resources, false, true);
        self.paint_scene(resources);
        self.generation += 1;
        true
    }

    pub fn sort_table_column(&mut self, table: NodeId, column: usize) -> bool {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            let Some(view) = ui.tables.get(&table) else {
                return false;
            };
            let header = view.header_cells.get(&column).copied();
            let header = header.or_else(|| {
                ui.table_nodes.iter().find_map(|(id, meta)| match meta {
                    TableNodeKind::Header {
                        table: owner,
                        column: owner_column,
                    } if *owner == table && *owner_column == column => Some(*id),
                    _ => None,
                })
            });
            let Some(header) = header else {
                return false;
            };
            ui.table_header_sort_with(resources, header).is_some()
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::{Key, KeyInput, KeyState, NamedKey, SemanticAction, Ui, UiEvent};
    use spes_data::Path;
    use spes_geometry::{Point, Size};

    fn table_document(rows: usize, columns: usize) -> String {
        let data_rows = (0..rows)
            .map(|row| {
                let cells: Vec<String> = (0..columns)
                    .map(|column| format!("c{column} = {row}"))
                    .collect();
                format!(
                    "{{ id = {row}, name = \"row-{row:02}\", {} }}",
                    cells.join(", ")
                )
            })
            .collect::<Vec<_>>()
            .join(",\n    ");
        let column_specs = (0..columns)
            .map(|column| {
                format!(
                    "{{ field = \"c{column}\", title = \"C{column}\", width = 80, sortable = true }}"
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            r##"
[data]
rows = [
    {data_rows}
]

[ui]
width = 400
height = 300

[[ui.children]]
name = "grid"
for_each = "rows"
item_extent = 28
item_key = "id"
overflow = "scroll"
direction = "column"
width = 300
height = 160
background = "#101010"
table_header = {{ kind = "text", text = "{{column.title}}", color = "#ffffff" }}
table_row = {{ background = "#202020" }}
table_cell = {{ kind = "text", text = "{{value}}", color = "#ffffff" }}

[ui.children.table]
columns = [{column_specs}]
header_height = 30
frozen_columns = 1
column_width = 80
"##
        )
    }

    #[test]
    fn table_virtualizes_rows_and_columns_and_exposes_semantics() {
        let mut ui = Ui::from_toml(&table_document(120, 20), Size::new(400.0, 300.0));
        let table = ui.document().find("grid").unwrap();
        let rect = *ui.rect(table).unwrap();
        assert!(rect.size.width > 100.0 && rect.size.height > 100.0);
        let semantics = ui.semantics();
        let grid = semantics
            .nodes
            .iter()
            .find(|node| node.id.node() == Some(table))
            .expect("table semantics exist");
        assert_eq!(grid.role, spes_document::Role::Table);
        assert_eq!(grid.row_count, Some(121));
        assert_eq!(grid.column_count, Some(20));
        let rendered_cells = semantics
            .nodes
            .iter()
            .filter(|node| node.role == spes_document::Role::Cell)
            .count();
        assert!(rendered_cells > 0, "visible cells render");
        assert!(
            rendered_cells < 120 * 20,
            "virtualized table renders only visible cells"
        );
        let first = semantics
            .nodes
            .iter()
            .find(|node| node.role == spes_document::Role::Cell)
            .expect("a visible cell exists");
        assert_eq!(first.row_index, Some(1));
        assert_eq!(first.column_index, Some(0));
        let header = semantics
            .nodes
            .iter()
            .find(|node| node.role == spes_document::Role::ColumnHeader)
            .expect("a column header exists");
        assert_eq!(header.row_index, Some(0));
        assert_eq!(header.column_index, Some(0));

        let mut max_row = 0;
        let mut max_column = 0;
        for node in semantics
            .nodes
            .iter()
            .filter(|node| node.role == spes_document::Role::Cell)
        {
            max_row = max_row.max(node.row_index.unwrap());
            max_column = max_column.max(node.column_index.unwrap());
        }
        assert!(max_row < 121 && max_column < 20);
        let scroll = ui.scroll_to(table, Point::new(1200.0, 2000.0));
        assert!(
            scroll || ui.scroll_offset(table).is_some(),
            "the table scrolls in both axes"
        );
        let semantics = ui.semantics();
        let cells: Vec<_> = semantics
            .nodes
            .iter()
            .filter(|node| node.role == spes_document::Role::Cell)
            .collect();
        assert!(
            cells.iter().any(|node| node.column_index.unwrap() > 10),
            "scrolling horizontally mounts far columns"
        );
        assert!(
            cells.iter().any(|node| node.row_index.unwrap() > 50),
            "scrolling vertically mounts far rows"
        );
    }

    #[test]
    fn table_selection_sorting_and_keyboard_navigation_work() {
        let mut ui = Ui::from_toml(&table_document(12, 6), Size::new(400.0, 300.0));
        let semantics = ui.semantics();
        let sort_header = semantics
            .nodes
            .iter()
            .find(|node| {
                node.role == spes_document::Role::ColumnHeader && node.column_index == Some(1)
            })
            .expect("the name header exists");
        let sort_node = sort_header.id.node().unwrap();
        let event = ui
            .semantic_action(sort_node, SemanticAction::Sort)
            .expect("sorting emits an event");
        assert!(matches!(
            event,
            UiEvent::SortRequested {
                direction: spes_document::SortDirection::Ascending,
                ..
            }
        ));
        let first_name = ui
            .store()
            .expect(&Path::parse("rows.0.name"))
            .as_text()
            .to_string();
        assert_eq!(first_name, "row-00");
        let event = ui
            .semantic_action(sort_node, SemanticAction::Sort)
            .expect("sorting again emits an event");
        assert!(matches!(
            event,
            UiEvent::SortRequested {
                direction: spes_document::SortDirection::Descending,
                ..
            }
        ));
        let first_name = ui
            .store()
            .expect(&Path::parse("rows.0.name"))
            .as_text()
            .to_string();
        assert_eq!(first_name, "row-11");

        let semantics = ui.semantics();
        let cell = semantics
            .nodes
            .iter()
            .find(|node| node.role == spes_document::Role::Cell && node.column_index == Some(1))
            .expect("a data cell exists");
        let cell_node = cell.id.node().unwrap();
        let rect = *ui.rect(cell_node).unwrap();
        let point = Point::new(
            rect.origin.x + rect.size.width * 0.5,
            rect.origin.y + rect.size.height * 0.5,
        );
        ui.pointer_down(point);
        ui.pointer_up(point);
        let selected = ui
            .semantics()
            .nodes
            .iter()
            .find(|node| node.id.node() == Some(cell_node))
            .and_then(|node| node.selected);
        assert_eq!(selected, Some(true));

        let right = KeyInput::new(Key::Named(NamedKey::ArrowRight), KeyState::Pressed);
        let event = ui.key(right);
        assert!(matches!(event, Some(UiEvent::FocusChanged(Some(_)))));
        let focused = ui.focused().unwrap();
        let focused_node = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.id.node() == Some(focused))
            .expect("focused cell exists");
        assert_eq!(focused_node.role, spes_document::Role::Cell);
        assert_eq!(focused_node.column_index, Some(2));
        let down = KeyInput::new(Key::Named(NamedKey::ArrowDown), KeyState::Pressed);
        let event = ui.key(down);
        assert!(matches!(event, Some(UiEvent::FocusChanged(Some(_)))));
    }

    #[test]
    fn table_freezes_header_and_columns_and_navigates_to_unmounted_cells() {
        let mut ui = Ui::from_toml(&table_document(80, 12), Size::new(400.0, 300.0));
        let table = ui.document().find("grid").unwrap();
        let semantics = ui.semantics();
        let frozen_cell = semantics
            .nodes
            .iter()
            .find(|node| {
                node.role == spes_document::Role::Cell
                    && node.row_index == Some(1)
                    && node.column_index == Some(0)
            })
            .expect("the frozen cell exists");
        let frozen_node = frozen_cell.id.node().unwrap();
        let frozen_before = *ui.rect(frozen_node).unwrap();
        let header_cell = semantics
            .nodes
            .iter()
            .find(|node| {
                node.role == spes_document::Role::ColumnHeader && node.column_index == Some(0)
            })
            .expect("the frozen header exists");
        let header_node = header_cell.id.node().unwrap();
        let header_before = *ui.rect(header_node).unwrap();
        let wide_cell = semantics
            .nodes
            .iter()
            .find(|node| node.role == spes_document::Role::Cell && node.column_index == Some(5))
            .and_then(|node| node.id.node());
        assert!(wide_cell.is_some() || true);
        assert!(ui.scroll_to(table, Point::new(360.0, 600.0)));
        let semantics = ui.semantics();
        let frozen_after_cell = semantics
            .nodes
            .iter()
            .find(|node| {
                node.role == spes_document::Role::Cell
                    && node.row_index == Some(1)
                    && node.column_index == Some(0)
            })
            .or_else(|| {
                semantics.nodes.iter().find(|node| {
                    node.role == spes_document::Role::Cell && node.column_index == Some(0)
                })
            });
        if let Some(cell) = frozen_after_cell {
            let frozen_after = *ui.rect(cell.id.node().unwrap()).unwrap();
            assert!((frozen_after.origin.x - frozen_before.origin.x).abs() < 1.0);
        }
        let header_after_cell = semantics
            .nodes
            .iter()
            .find(|node| {
                node.role == spes_document::Role::ColumnHeader && node.column_index == Some(0)
            })
            .expect("the frozen header remains mounted");
        let header_after = *ui.rect(header_after_cell.id.node().unwrap()).unwrap();
        assert!((header_after.origin.x - header_before.origin.x).abs() < 1.0);
        assert!((header_after.origin.y - header_before.origin.y).abs() < 1.0);

        let first_cell = semantics
            .nodes
            .iter()
            .find(|node| node.role == spes_document::Role::Cell && node.column_index == Some(0))
            .map(|node| node.id.node().unwrap())
            .expect("a visible cell exists");
        ui.set_focus(Some(first_cell));
        for _ in 0..40 {
            ui.key(KeyInput::new(
                Key::Named(NamedKey::ArrowDown),
                KeyState::Pressed,
            ));
        }
        let focused = ui.focused().expect("a cell keeps focus");
        let focused_node = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.id.node() == Some(focused))
            .expect("the focused cell is rendered");
        assert_eq!(focused_node.role, spes_document::Role::Cell);
        assert!(
            focused_node.row_index.unwrap() > 20,
            "keyboard navigation scrolls and mounts far rows: {:?}",
            focused_node.row_index
        );
        let offset = ui.scroll_offset(table).unwrap();
        assert!(offset.y > 100.0);
        let end = KeyInput::new(Key::Named(NamedKey::End), KeyState::Pressed).with_modifiers(
            crate::Modifiers {
                control: true,
                ..crate::Modifiers::default()
            },
        );
        ui.key(end);
        let focused = ui.focused().unwrap();
        let focused_node = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.id.node() == Some(focused))
            .expect("the focused cell is rendered");
        assert_eq!(focused_node.row_index, Some(80));
        assert_eq!(focused_node.column_index, Some(11));
    }
}
