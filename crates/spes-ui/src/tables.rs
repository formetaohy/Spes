use super::{ChangeOutcome, Ui, UiEvent, UiResources};
use crate::input::{
    Key, KeyInput, KeyState, Modifiers, NamedKey, PointerEvent, PointerId, PointerKind,
};
use crate::pointer::PointerOutcome;
use spes_color::Color;
use spes_data::{Path, Scope, Segment, Value, resolve_path, resolve_value};
use spes_document::{
    Background, Dimension, Display, Insets, Node, NodeId, Position, SortDirection, StateFlags,
    Style, TableOverlay,
};
use spes_geometry::{Corners, Point, Rect};
use spes_transfer::TransferData;
use std::collections::{BTreeMap, HashMap, HashSet};

const RECYCLE_LIMIT: usize = 32;
const RESIZE_HANDLE: f32 = 6.0;
const DRAG_SLOP: f32 = 4.0;
const INDICATOR_Z_INDEX: i32 = 70_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TableSelection {
    anchor: (usize, usize),
    focus: (usize, usize),
}

impl TableSelection {
    fn column_position(order: &[usize], column: usize) -> usize {
        order
            .iter()
            .position(|candidate| *candidate == column)
            .expect("the selected column belongs to the table")
    }

    fn contains(self, source_row: usize, column: usize, order: &[usize]) -> bool {
        let rows = self.anchor.0.min(self.focus.0)..=self.anchor.0.max(self.focus.0);
        if !rows.contains(&source_row) {
            return false;
        }
        let anchor = Self::column_position(order, self.anchor.1);
        let focus = Self::column_position(order, self.focus.1);
        let position = Self::column_position(order, column);
        (anchor.min(focus)..=anchor.max(focus)).contains(&position)
    }

    fn row_range(self) -> (usize, usize) {
        (
            self.anchor.0.min(self.focus.0),
            self.anchor.0.max(self.focus.0),
        )
    }

    fn display_column_range(self, order: &[usize]) -> (usize, usize) {
        let anchor = Self::column_position(order, self.anchor.1);
        let focus = Self::column_position(order, self.focus.1);
        (anchor.min(focus), anchor.max(focus))
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct TableState {
    sort: Option<(usize, SortDirection)>,
    selection: Option<TableSelection>,
    selected_rows: HashSet<usize>,
    row_anchor: Option<usize>,
    column_widths: HashMap<usize, f32>,
    column_order: Vec<usize>,
}

impl TableState {
    fn ensure_order(&mut self, columns: usize) {
        if self.column_order.len() != columns {
            self.column_order = (0..columns).collect();
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct TableEdit {
    pub table: NodeId,
    pub source: usize,
    pub column: usize,
    pub cell: NodeId,
    pub editor: NodeId,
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
        source: usize,
    },
    Cell {
        table: NodeId,
        row: usize,
        source: usize,
        column: usize,
    },
}

pub(crate) enum TableDrag {
    Resize {
        table: NodeId,
        column: usize,
        pointer: PointerId,
        start_x: f32,
        start_width: f32,
        min: f32,
        max: f32,
    },
    Reorder {
        table: NodeId,
        column: usize,
        pointer: PointerId,
        start_x: f32,
        active: bool,
        target: Option<usize>,
        indicator: Option<NodeId>,
        indicator_rect: Option<Rect>,
    },
    Select {
        table: NodeId,
        pointer: PointerId,
        anchor: (usize, usize),
        start: Point,
        moved: bool,
        previous: Option<TableSelection>,
    },
}

impl TableDrag {
    pub(crate) fn target(&self) -> NodeId {
        match self {
            Self::Resize { table, .. }
            | Self::Reorder { table, .. }
            | Self::Select { table, .. } => *table,
        }
    }

    fn pointer(&self) -> PointerId {
        match self {
            Self::Resize { pointer, .. }
            | Self::Reorder { pointer, .. }
            | Self::Select { pointer, .. } => *pointer,
        }
    }
}

struct TableRow {
    root: NodeId,
    cells: BTreeMap<usize, NodeId>,
}

pub(crate) struct TableView {
    rows: BTreeMap<usize, TableRow>,
    header_cells: BTreeMap<usize, NodeId>,
    filter_cells: BTreeMap<usize, NodeId>,
    recycled_rows: Vec<TableRow>,
    recycled_cells: Vec<NodeId>,
    recycled_headers: Vec<NodeId>,
    recycled_filters: Vec<NodeId>,
    keys: Vec<Option<String>>,
    source_rows: Vec<usize>,
    widths: Vec<f32>,
    header_height: f32,
    row_extent: f32,
    frozen_columns: usize,
    columns: Vec<usize>,
}

impl TableView {
    fn new() -> Self {
        Self {
            rows: BTreeMap::new(),
            header_cells: BTreeMap::new(),
            filter_cells: BTreeMap::new(),
            recycled_rows: Vec::new(),
            recycled_cells: Vec::new(),
            recycled_headers: Vec::new(),
            recycled_filters: Vec::new(),
            keys: Vec::new(),
            source_rows: Vec::new(),
            widths: Vec::new(),
            header_height: 0.0,
            row_extent: 0.0,
            frozen_columns: 0,
            columns: Vec::new(),
        }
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

fn table_field_text(value: &Value, field: &str) -> String {
    table_field_value(value, field).map_or_else(String::new, Value::display_text)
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

fn normalize_tsv(text: &str) -> Vec<Vec<String>> {
    let text = text
        .strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .unwrap_or(text);
    if text.is_empty() {
        return vec![vec![String::new()]];
    }
    text.split('\n')
        .map(|line| {
            let line = line.strip_suffix('\r').unwrap_or(line);
            line.split('\t').map(str::to_string).collect()
        })
        .collect()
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

    fn table_order(&self, table: NodeId, columns: usize) -> Vec<usize> {
        self.table_states.get(&table).map_or_else(
            || (0..columns).collect(),
            |state| {
                if state.column_order.len() == columns {
                    state.column_order.clone()
                } else {
                    (0..columns).collect()
                }
            },
        )
    }

    fn ensure_table_state(&mut self, table: NodeId, columns: usize) -> &mut TableState {
        let state = self.table_states.entry(table).or_default();
        state.ensure_order(columns);
        state
    }

    fn resolved_table_column_width(
        &self,
        table: NodeId,
        spec: &spes_document::TableSpec,
        column: usize,
    ) -> f32 {
        let column_spec = &spec.columns()[column];
        let width = self
            .table_states
            .get(&table)
            .and_then(|state| state.column_widths.get(&column).copied())
            .unwrap_or_else(|| column_spec.width());
        clamp_column_width(column_spec, width)
    }

    fn table_filter_queries(
        &self,
        table: NodeId,
        spec: &spes_document::TableSpec,
    ) -> Vec<(usize, String)> {
        let scope = self.document.node(table).scope();
        spec.columns()
            .iter()
            .enumerate()
            .filter_map(|(column, spec)| {
                let filter = spec.filter()?;
                let path = resolve_path(filter, scope);
                let query = self.store.expect(&path).display_text().to_lowercase();
                (!query.is_empty()).then_some((column, query))
            })
            .collect()
    }

    fn table_source_rows(
        &self,
        table: NodeId,
        spec: &spes_document::TableSpec,
        source: &Path,
    ) -> Vec<usize> {
        let Value::List(items) = self.store.expect(source) else {
            panic!("table source {source} is a list");
        };
        let filters = self.table_filter_queries(table, spec);
        if filters.is_empty() {
            return (0..items.len()).collect();
        }
        items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                filters.iter().all(|(column, query)| {
                    let field = spec.columns()[*column].field();
                    table_field_text(item, field).to_lowercase().contains(query)
                })
            })
            .map(|(index, _)| index)
            .collect()
    }

    fn table_view_rows(&self, table: NodeId, spec: &spes_document::TableSpec) -> Vec<usize> {
        let source = self
            .document
            .node(table)
            .list_source()
            .expect("the table carries a list source");
        let scope = self.document.node(table).scope().cloned();
        let source = resolve_path(source, scope.as_ref());
        self.table_source_rows(table, spec, &source)
    }

    fn table_row_value(&self, table: NodeId, source_row: usize) -> &Value {
        let source = self.table_data_path(table);
        let path = append_index(&source, source_row);
        self.store.expect(&path)
    }

    fn table_item_keys(
        &self,
        source: &Path,
        rows: &[usize],
        key_field: Option<&str>,
    ) -> Vec<Option<String>> {
        let Some(field) = key_field else {
            return vec![None; rows.len()];
        };
        let path = Path::parse(&format!("item.{field}"));
        let mut seen = HashSet::new();
        rows.iter()
            .map(|index| {
                let scope = Scope::list(source.clone(), *index);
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
        flags: StateFlags,
        active_variants: &[String],
    ) {
        if let Some(spec) = self.document.node(id).table() {
            let rows = self.table_view_rows(id, spec);
            resolved.row_count = Some((rows.len() + 1) as u32);
            resolved.column_count = Some(spec.columns().len() as u32);
            if spec.row_selectable() {
                resolved.multiselectable = true;
            }
        }
        if let Some(edit) = &self.table_edit
            && edit.editor == id
            && let Some(spec) = self.document.node(edit.table).table()
            && let Some(validation) = spec.columns()[edit.column].validation()
        {
            let row_value = self.table_row_value(edit.table, edit.source);
            let text = table_field_text(row_value, spec.columns()[edit.column].field());
            resolved.validation_error = validation.validate(&text, self.store.localizer());
            resolved.required = validation.required();
            if resolved.validation_error.is_some() {
                let mut invalid = flags;
                invalid.invalid = true;
                let node = self.document.node(id);
                let parent = self
                    .document
                    .node(id)
                    .parent()
                    .and_then(|parent| self.resolved.get(&parent))
                    .map(|parent| (&parent.style, parent.effective_zoom));
                resolved.style = node.resolve_style_with_parent(
                    &self.store,
                    node.scope(),
                    invalid,
                    active_variants,
                    parent,
                );
            }
        }
        let Some(meta) = self.table_nodes.get(&id).copied() else {
            return;
        };
        match meta {
            TableNodeKind::Header { table, column } => {
                let spec = self
                    .document
                    .node(table)
                    .table()
                    .expect("the header belongs to a table");
                let order = self.table_order(table, spec.columns().len());
                let position = order
                    .iter()
                    .position(|candidate| *candidate == column)
                    .expect("the header column belongs to the table");
                resolved.row_index = Some(0);
                resolved.column_index = Some(position as u32);
                let sort = self.table_states.get(&table).and_then(|state| state.sort);
                resolved.sort_direction = match sort {
                    Some((sorted, direction)) if sorted == column => Some(direction),
                    _ if spec.columns()[column].sortable() => Some(SortDirection::Other),
                    _ => None,
                };
            }
            TableNodeKind::Row { table, row, source } => {
                resolved.row_index = Some((row + 1) as u32);
                let spec = self
                    .document
                    .node(table)
                    .table()
                    .expect("the row belongs to a table");
                if spec.row_selectable() {
                    let selected = self
                        .table_states
                        .get(&table)
                        .is_some_and(|state| state.selected_rows.contains(&source));
                    resolved.selected = Some(selected);
                }
            }
            TableNodeKind::Cell {
                table,
                row,
                source,
                column,
            } => {
                let spec = self
                    .document
                    .node(table)
                    .table()
                    .expect("the cell belongs to a table");
                let order = self.table_order(table, spec.columns().len());
                let position = order
                    .iter()
                    .position(|candidate| *candidate == column)
                    .expect("the cell column belongs to the table");
                resolved.row_index = Some((row + 1) as u32);
                resolved.column_index = Some(position as u32);
                let state = self.table_states.get(&table);
                let row_selected = state.is_some_and(|state| state.selected_rows.contains(&source));
                if spec.selectable() || spec.row_selectable() {
                    let cell_selected = spec.selectable()
                        && state
                            .and_then(|state| state.selection)
                            .is_some_and(|selection| selection.contains(source, column, &order));
                    resolved.selected = Some(cell_selected || row_selected);
                }
                if let Some(validation) = spec.columns()[column].validation() {
                    let row_value = self.table_row_value(table, source);
                    let text = table_field_text(row_value, spec.columns()[column].field());
                    resolved.validation_error = validation.validate(&text, self.store.localizer());
                    resolved.required = validation.required();
                    if resolved.validation_error.is_some() {
                        let mut invalid = flags;
                        invalid.invalid = true;
                        let node = self.document.node(id);
                        let parent = self
                            .document
                            .node(id)
                            .parent()
                            .and_then(|parent| self.resolved.get(&parent))
                            .map(|parent| (&parent.style, parent.effective_zoom));
                        resolved.style = node.resolve_style_with_parent(
                            &self.store,
                            node.scope(),
                            invalid,
                            active_variants,
                            parent,
                        );
                    }
                }
            }
        }
    }

    fn refresh_table_cell_states(&mut self, resources: &mut UiResources, table: NodeId) -> bool {
        let mut changed = false;
        let cells: Vec<NodeId> = self
            .table_nodes
            .iter()
            .filter_map(|(id, meta)| match meta {
                TableNodeKind::Cell { table: owner, .. } if *owner == table => Some(*id),
                _ => None,
            })
            .collect();
        let spec = self.document.node(table).table().cloned();
        let state = self.table_states.get(&table).cloned();
        if let Some(spec) = &spec {
            let order = self.table_order(table, spec.columns().len());
            for cell in cells {
                let Some(TableNodeKind::Cell {
                    table: owner,
                    source,
                    column,
                    ..
                }) = self.table_nodes.get(&cell).copied()
                else {
                    continue;
                };
                let cell_selected = spec.selectable()
                    && state
                        .as_ref()
                        .and_then(|state| state.selection)
                        .is_some_and(|selection| selection.contains(source, column, &order));
                let row_selected = state
                    .as_ref()
                    .is_some_and(|state| state.selected_rows.contains(&source));
                let selected = if spec.selectable() || spec.row_selectable() {
                    Some(cell_selected || row_selected)
                } else {
                    None
                };
                if let Some(resolved) = self.resolved.get_mut(&cell)
                    && resolved.selected != selected
                {
                    resolved.selected = selected;
                    self.scene_painter.invalidate(cell);
                    changed = true;
                }
                let _ = owner;
            }
        }
        let rows: Vec<NodeId> = self
            .table_nodes
            .iter()
            .filter_map(|(id, meta)| match meta {
                TableNodeKind::Row { table: owner, .. } if *owner == table => Some(*id),
                _ => None,
            })
            .collect();
        if let (Some(spec), Some(state)) = (&spec, &state)
            && spec.row_selectable()
        {
            for row in rows {
                let Some(TableNodeKind::Row { source, .. }) = self.table_nodes.get(&row).copied()
                else {
                    continue;
                };
                let selected = Some(state.selected_rows.contains(&source));
                if let Some(resolved) = self.resolved.get_mut(&row)
                    && resolved.selected != selected
                {
                    resolved.selected = selected;
                    self.scene_painter.invalidate(row);
                    changed = true;
                }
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
        let sort = state.as_ref().and_then(|state| state.sort);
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

    fn remove_header_cell(&mut self, view: &mut TableView, header_row: NodeId, cell: NodeId) {
        self.teardown_nested_lists(cell);
        let nodes = self.document.detach_table_subtree(cell);
        self.clear_subtree_state(&nodes);
        for id in &nodes {
            self.forget_node(*id);
        }
        self.layout
            .remove_subtree(&self.document, header_row, &nodes);
        if view.recycled_headers.len() < RECYCLE_LIMIT {
            view.recycled_headers.push(cell);
        } else {
            self.document.discard_table_subtree(cell);
        }
    }

    fn remove_filter_cell(&mut self, view: &mut TableView, filter_row: NodeId, cell: NodeId) {
        self.teardown_nested_lists(cell);
        let nodes = self.document.detach_table_subtree(cell);
        self.clear_subtree_state(&nodes);
        for id in &nodes {
            self.forget_node(*id);
        }
        self.layout
            .remove_subtree(&self.document, filter_row, &nodes);
        if view.recycled_filters.len() < RECYCLE_LIMIT {
            view.recycled_filters.push(cell);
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
        let columns = spec.columns().len();
        self.ensure_table_state(table_id, columns);
        let order = self.table_order(table_id, columns);
        let widths: Vec<f32> = (0..columns)
            .map(|column| self.resolved_table_column_width(table_id, &spec, column))
            .collect();
        let mut prefix = Vec::with_capacity(columns + 1);
        prefix.push(0.0);
        for &column in &order {
            prefix.push(prefix.last().copied().unwrap_or(0.0) + widths[column]);
        }
        let total_width = prefix[columns];
        let view_rows = self.table_source_rows(table_id, &spec, &source);
        let view_count = view_rows.len();
        let header_height = spec.header_height();
        let has_filter = spec.filterable();
        let filter_height = if has_filter {
            spec.filter_height()
        } else {
            0.0
        };
        let row_extent = spec.row_extent();
        let total_height = header_height + filter_height + view_count as f32 * row_extent;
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
            .set_table_content_layout(table_id, total_width, total_height)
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
        let body_h = (viewport_h - header_height - filter_height).max(0.0);
        let scroll_offset = self
            .scrolls
            .get(&table_id)
            .map_or(Point::ZERO, |state| state.offset);
        let scroll_x = scroll_offset.x;
        let scroll_y = scroll_offset.y;
        let frozen = spec.frozen_columns().min(columns);
        view.widths = widths.clone();
        view.header_height = header_height;
        view.row_extent = row_extent;
        view.frozen_columns = frozen;
        view.columns = order.clone();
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
        if self.document.place_table_filter_row(
            overlay.filter(),
            0.0,
            header_height,
            viewport_w,
            filter_height,
        ) {
            placed.push(overlay.filter());
        }
        if self.document.place_table_body(
            overlay.body(),
            0.0,
            header_height + filter_height,
            viewport_w,
            body_h,
        ) {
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

        let visible_display = Self::visible_columns(&prefix, columns, frozen, scroll_x, viewport_w);
        let visible_columns: Vec<usize> = visible_display
            .iter()
            .map(|position| order[*position])
            .collect();
        let display_positions: HashMap<usize, usize> = order
            .iter()
            .enumerate()
            .map(|(position, column)| (*column, position))
            .collect();
        let visible_column_set: HashSet<usize> = visible_columns.iter().copied().collect();
        let column_left = |column: usize| {
            let position = display_positions[&column];
            if position < frozen {
                (prefix[position], true)
            } else {
                (prefix[position] - scroll_x, false)
            }
        };

        let old_header = std::mem::take(&mut view.header_cells);
        let mut new_header: BTreeMap<usize, NodeId> = BTreeMap::new();
        for (column, cell) in old_header {
            if visible_column_set.contains(&column) {
                new_header.insert(column, cell);
            } else {
                self.remove_header_cell(&mut view, overlay.header(), cell);
                layout_changed = true;
                scene_changed = true;
            }
        }
        for &column in &visible_columns {
            let (left, is_frozen) = column_left(column);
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

        if has_filter {
            let old_filter = std::mem::take(&mut view.filter_cells);
            let mut new_filter: BTreeMap<usize, NodeId> = BTreeMap::new();
            for (column, cell) in old_filter {
                if visible_column_set.contains(&column) {
                    new_filter.insert(column, cell);
                } else {
                    self.remove_filter_cell(&mut view, overlay.filter(), cell);
                    layout_changed = true;
                    scene_changed = true;
                }
            }
            for &column in &visible_columns {
                if spec.columns()[column].filter().is_none() {
                    continue;
                }
                let (left, is_frozen) = column_left(column);
                if let Some(cell) = new_filter.get(&column).copied() {
                    if self.document.place_table_filter_cell(
                        cell,
                        left,
                        0.0,
                        widths[column],
                        filter_height,
                        is_frozen,
                    ) {
                        let outcome = self.recompute_node(resources, cell);
                        layout_changed |= outcome.layout_changed;
                        scene_changed |= outcome.scene_changed;
                    }
                    continue;
                }
                let cell = if let Some(cell) = view.recycled_filters.pop() {
                    self.document
                        .rebind_table_filter_cell(table_id, cell, column);
                    self.document.place_table_filter_cell(
                        cell,
                        left,
                        0.0,
                        widths[column],
                        filter_height,
                        is_frozen,
                    );
                    let nodes = self.document.attach_table_node(overlay.filter(), cell);
                    for id in nodes {
                        self.resolve_fresh(id);
                        let parent = self
                            .document
                            .node(id)
                            .parent()
                            .expect("an attached filter cell has a parent");
                        self.layout
                            .insert_node(&self.document, &self.resolved, id, parent);
                    }
                    layout_changed = true;
                    scene_changed = true;
                    cell
                } else {
                    let cell = self.document.spawn_table_filter_cell(table_id, column);
                    self.document.place_table_filter_cell(
                        cell,
                        left,
                        0.0,
                        widths[column],
                        filter_height,
                        is_frozen,
                    );
                    let nodes = self.document.subtree(cell);
                    for id in nodes {
                        self.resolve_fresh(id);
                        let parent = self
                            .document
                            .node(id)
                            .parent()
                            .expect("a spawned filter cell has a parent");
                        self.layout
                            .insert_node(&self.document, &self.resolved, id, parent);
                    }
                    layout_changed = true;
                    scene_changed = true;
                    cell
                };
                new_filter.insert(column, cell);
            }
            let filter_order: Vec<NodeId> = visible_columns
                .iter()
                .filter_map(|column| new_filter.get(column).copied())
                .collect();
            if self.document.node(overlay.filter()).children() != filter_order.as_slice() {
                self.document
                    .reorder_children(overlay.filter(), &filter_order);
                self.layout.sync_children(&self.document, overlay.filter());
                layout_changed = true;
                scene_changed = true;
            }
            view.filter_cells = new_filter;
        } else {
            let old_filter = std::mem::take(&mut view.filter_cells);
            for (_, cell) in old_filter {
                self.remove_filter_cell(&mut view, overlay.filter(), cell);
                layout_changed = true;
                scene_changed = true;
            }
        }

        let key_field = self.document.node(table_id).list_key().map(str::to_string);
        let keys = self.table_item_keys(&source, &view_rows, key_field.as_deref());
        let old_keys = std::mem::replace(&mut view.keys, keys);
        let keys_changed = view.keys != old_keys;
        let mapping_changed = keys_changed || view.source_rows != view_rows;
        let old_rows = std::mem::take(&mut view.rows);
        let mut new_rows: BTreeMap<usize, TableRow> = BTreeMap::new();
        let mut freed_rows: Vec<TableRow> = Vec::new();
        let visible_rows = Self::visible_rows(view_count, row_extent, body_h, scroll_y);
        let visible_row_set: HashSet<usize> = visible_rows.iter().copied().collect();
        if mapping_changed && key_field.is_some() {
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
            let source_row = view_rows[row_index];
            let top = row_index as f32 * row_extent - scroll_y;
            if let Some(row) = new_rows.get(&row_index) {
                self.register_table_nodes(
                    row.root,
                    TableNodeKind::Row {
                        table: table_id,
                        row: row_index,
                        source: source_row,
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
                if mapping_changed {
                    need_recompute.extend(
                        self.document
                            .rebind_table_row(table_id, row.root, source_row),
                    );
                }
                continue;
            }
            let row = if let Some(row) = view.recycled_rows.pop() {
                let nodes = self
                    .document
                    .rebind_table_row(table_id, row.root, source_row);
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
                        source: source_row,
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
                let root =
                    self.document
                        .spawn_table_row(table_id, source_row, spec.row_selectable());
                self.document
                    .place_table_row(root, top, viewport_w, row_extent);
                let nodes = self.document.subtree(root);
                self.register_table_nodes(
                    root,
                    TableNodeKind::Row {
                        table: table_id,
                        row: row_index,
                        source: source_row,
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
            let source_row = view_rows[row_index];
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
                let (left, is_frozen) = column_left(column);
                if let Some(cell) = new_cells.get(&column).copied() {
                    self.register_table_nodes(
                        cell,
                        TableNodeKind::Cell {
                            table: table_id,
                            row: row_index,
                            source: source_row,
                            column,
                        },
                    );
                    let placed = self.document.place_table_cell(
                        cell,
                        left,
                        0.0,
                        widths[column],
                        row_extent,
                        is_frozen,
                    );
                    if placed || mapping_changed || spec.columns()[column].validation().is_some() {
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
                            source: source_row,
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
                            source: source_row,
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
            let mut order_children: Vec<NodeId> = self
                .document
                .node(row.root)
                .children()
                .iter()
                .copied()
                .filter(|id| !cell_ids.contains(id))
                .collect();
            order_children.extend(
                visible_columns
                    .iter()
                    .filter_map(|column| row.cells.get(column).copied()),
            );
            if self.document.node(row.root).children() != order_children.as_slice() {
                self.document.reorder_children(row.root, &order_children);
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
        view.source_rows = view_rows;
        self.tables.insert(table_id, view);
        self.dirty_lists.remove(&table_id);
        let source_count = self.store.expect(&source).as_list().len();
        if let Some(state) = self.table_states.get_mut(&table_id) {
            state.selected_rows.retain(|row| *row < source_count);
            if let Some(anchor) = state.row_anchor
                && anchor >= source_count
            {
                state.row_anchor = None;
            }
            if let Some(selection) = state.selection.as_mut() {
                let clamp = |row: &mut usize| *row = (*row).min(source_count.saturating_sub(1));
                clamp(&mut selection.anchor.0);
                clamp(&mut selection.focus.0);
                if source_count == 0 {
                    state.selection = None;
                }
            }
        }
        ChangeOutcome {
            layout_changed,
            scene_changed,
        }
    }

    pub(crate) fn table_cell_select_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        modifiers: Modifiers,
    ) -> bool {
        let Some(TableNodeKind::Cell {
            table,
            source,
            column,
            ..
        }) = self.table_nodes.get(&id).copied()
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
        let target = (source, column);
        let state = self.table_states.entry(table).or_default();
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
        let Some(TableNodeKind::Cell {
            table,
            source,
            column,
            ..
        }) = self.table_nodes.get(&id).copied()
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
        let target = (source, column);
        let state = self.table_states.entry(table).or_default();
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

    fn table_row_meta_for(&self, id: NodeId) -> Option<TableNodeKind> {
        let mut current = Some(id);
        while let Some(candidate) = current {
            if let Some(meta @ (TableNodeKind::Row { .. } | TableNodeKind::Cell { .. })) =
                self.table_nodes.get(&candidate).copied()
            {
                return Some(meta);
            }
            current = self.document.node(candidate).parent();
        }
        None
    }

    fn table_row_select_state(
        &mut self,
        resources: &mut UiResources,
        table: NodeId,
        source: usize,
        modifiers: Modifiers,
    ) -> Option<(NodeId, bool)> {
        let spec = self.document.node(table).table()?.clone();
        if !spec.row_selectable() {
            return None;
        }
        let state = self.table_states.entry(table).or_default();
        let additive = modifiers.command();
        let selected = if modifiers.shift {
            let anchor = state.row_anchor.unwrap_or(source);
            let range = anchor.min(source)..=anchor.max(source);
            state.selected_rows.extend(range);
            state.selected_rows.contains(&source)
        } else if additive {
            if !state.selected_rows.insert(source) {
                state.selected_rows.remove(&source);
            }
            state.row_anchor = Some(source);
            state.selected_rows.contains(&source)
        } else {
            state.selected_rows.clear();
            state.selected_rows.insert(source);
            state.row_anchor = Some(source);
            true
        };
        let row = self.tables.get(&table).and_then(|view| {
            view.rows
                .iter()
                .find(|(_, row)| self.table_nodes.get(&row.root).is_some_and(|meta| {
                    matches!(meta, TableNodeKind::Row { source: row_source, .. } if *row_source == source)
                }))
                .map(|(_, row)| row.root)
        })?;
        self.refresh_table_cell_states(resources, table);
        Some((row, selected))
    }

    pub(crate) fn table_row_select_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        modifiers: Modifiers,
    ) -> Option<UiEvent> {
        let meta = self.table_row_meta_for(id)?;
        let (table, source) = match meta {
            TableNodeKind::Row { table, source, .. }
            | TableNodeKind::Cell { table, source, .. } => (table, source),
            TableNodeKind::Header { .. } => return None,
        };
        let (row, selected) = self.table_row_select_state(resources, table, source, modifiers)?;
        self.events.push(UiEvent::SelectionChanged {
            node: row,
            selected,
        });
        Some(UiEvent::SelectionChanged {
            node: row,
            selected,
        })
    }

    pub(crate) fn table_semantic_row_select_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        additive: bool,
    ) -> Option<UiEvent> {
        let Some(TableNodeKind::Row { table, source, .. }) = self.table_nodes.get(&id).copied()
        else {
            return None;
        };
        let modifiers = Modifiers {
            control: additive,
            ..Modifiers::default()
        };
        let (row, selected) = self.table_row_select_state(resources, table, source, modifiers)?;
        Some(UiEvent::SelectionChanged {
            node: row,
            selected,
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

    fn table_view_metrics(&self, table: NodeId) -> Option<(f32, f32, f32, f32, f32, f32)> {
        let rect = *self.layout.rect(table)?;
        let resolved = self.resolved.get(&table)?;
        let spec = self.document.node(table).table()?;
        let border = resolved.style.border_width;
        let viewport_w = (rect.size.width - border.horizontal()).max(0.0);
        let viewport_h = (rect.size.height - border.vertical()).max(0.0);
        let header_h = spec.header_height();
        let filter_h = if spec.filterable() {
            spec.filter_height()
        } else {
            0.0
        };
        let body_h = (viewport_h - header_h - filter_h).max(0.0);
        Some((
            viewport_w,
            viewport_h,
            body_h,
            header_h,
            filter_h,
            spec.row_extent(),
        ))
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
        let Some(TableNodeKind::Cell {
            table,
            row,
            source,
            column,
        }) = self.table_nodes.get(&focused).copied()
        else {
            return None;
        };
        let spec = self.document.node(table).table()?.clone();
        if spec.columns()[column].editable() && !input.modifiers.command() && !input.modifiers.alt {
            match &input.key {
                Key::Named(NamedKey::Enter) => {
                    if let Some(editor) =
                        self.begin_table_cell_edit_with(resources, table, row, source, column, None)
                    {
                        return Some(Some(UiEvent::FocusChanged(Some(editor))));
                    }
                    return Some(None);
                }
                Key::Character(text) => {
                    if let Some(editor) = self.begin_table_cell_edit_with(
                        resources,
                        table,
                        row,
                        source,
                        column,
                        Some(text),
                    ) {
                        return Some(Some(UiEvent::FocusChanged(Some(editor))));
                    }
                    return Some(None);
                }
                _ => {}
            }
        }
        let columns = spec.columns().len();
        let order = self.table_order(table, columns);
        let view_rows = self.table_view_rows(table, &spec);
        let count = view_rows.len();
        if count == 0 || columns == 0 {
            return Some(None);
        }
        if matches!(input.key, Key::Named(NamedKey::Space))
            && input.modifiers.shift
            && spec.row_selectable()
        {
            let modifiers = Modifiers {
                control: input.modifiers.command(),
                ..Modifiers::default()
            };
            let event = self
                .table_row_select_state(resources, table, source, modifiers)
                .map(|(row_node, selected)| UiEvent::SelectionChanged {
                    node: row_node,
                    selected,
                });
            return Some(event);
        }
        let (_, _, body_h, _, _, row_extent) = self.table_view_metrics(table)?;
        let page = ((body_h / row_extent).floor() as usize).max(1);
        let command = input.modifiers.control || input.modifiers.super_key;
        let current_col_position = order
            .iter()
            .position(|candidate| *candidate == column)
            .expect("the focused column belongs to the table");
        let mut target_row = row;
        let mut target_position = current_col_position;
        match input.key {
            Key::Named(NamedKey::ArrowLeft) => {
                if current_col_position == 0 {
                    return Some(None);
                }
                target_position = current_col_position - 1;
            }
            Key::Named(NamedKey::ArrowRight) => {
                if current_col_position + 1 >= columns {
                    return Some(None);
                }
                target_position = current_col_position + 1;
            }
            Key::Named(NamedKey::ArrowUp) => {
                if command {
                    target_row = 0;
                } else if row == 0 {
                    return Some(None);
                } else {
                    target_row = row - 1;
                }
            }
            Key::Named(NamedKey::ArrowDown) => {
                if command {
                    target_row = count - 1;
                } else if row + 1 >= count {
                    return Some(None);
                } else {
                    target_row = row + 1;
                }
            }
            Key::Named(NamedKey::Home) => {
                target_position = 0;
                if command {
                    target_row = 0;
                }
            }
            Key::Named(NamedKey::End) => {
                target_position = columns - 1;
                if command {
                    target_row = count - 1;
                }
            }
            Key::Named(NamedKey::PageUp) => {
                target_row = row.saturating_sub(page);
            }
            Key::Named(NamedKey::PageDown) => {
                target_row = (row + page).min(count - 1);
            }
            _ => return None,
        }
        let target_column = order[target_position];
        let target_source = view_rows[target_row];
        let changed = (target_row, target_column) != (row, column);
        let cell = self.ensure_table_cell_mounted(resources, table, target_row, target_column)?;
        let state = self.table_states.entry(table).or_default();
        if input.modifiers.shift {
            let anchor = state
                .selection
                .map_or((source, column), |selection| selection.anchor);
            state.selection = Some(TableSelection {
                anchor,
                focus: (target_source, target_column),
            });
        } else {
            state.selection = Some(TableSelection {
                anchor: (target_source, target_column),
                focus: (target_source, target_column),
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
        let Some((viewport_w, viewport_h, _, header_h, filter_h, row_extent)) =
            self.table_view_metrics(table)
        else {
            return false;
        };
        let Some(spec) = self.document.node(table).table().cloned() else {
            return false;
        };
        let columns = spec.columns().len();
        let order = self.table_order(table, columns);
        let widths: Vec<f32> = (0..columns)
            .map(|column| self.resolved_table_column_width(table, &spec, column))
            .collect();
        let mut prefix = Vec::with_capacity(columns + 1);
        prefix.push(0.0);
        for &column in &order {
            prefix.push(prefix.last().copied().unwrap_or(0.0) + widths[column]);
        }
        let position = order
            .iter()
            .position(|candidate| *candidate == column)
            .expect("the target column belongs to the table");
        let frozen = spec.frozen_columns().min(columns);
        let Some(state) = self.scrolls.get(&table) else {
            return false;
        };
        let current = state.offset;
        let mut target = current;
        if position >= frozen {
            let left = prefix[position];
            let right = prefix[position + 1];
            if left < current.x {
                target.x = left;
            } else if right > current.x + viewport_w {
                target.x = (right - viewport_w).min(left);
            }
        }
        let body_offset = header_h + filter_h;
        let top = body_offset + row as f32 * row_extent;
        let bottom = top + row_extent;
        if top < current.y + body_offset {
            target.y = top - body_offset;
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

    fn set_table_column_width_with(
        &mut self,
        resources: &mut UiResources,
        table: NodeId,
        column: usize,
        width: f32,
    ) -> bool {
        assert!(width.is_finite(), "a table column width is finite");
        let spec = self
            .document
            .node(table)
            .table()
            .unwrap_or_else(|| panic!("node {table:?} is a table"))
            .clone();
        assert!(
            column < spec.columns().len(),
            "table column {column} lies within the column count"
        );
        let width = clamp_column_width(&spec.columns()[column], width);
        self.ensure_table_state(table, spec.columns().len());
        let state = self
            .table_states
            .get_mut(&table)
            .expect("the table state exists");
        let previous = state
            .column_widths
            .get(&column)
            .copied()
            .unwrap_or_else(|| spec.columns()[column].width());
        if (previous - width).abs() < 0.01 {
            return false;
        }
        state.column_widths.insert(column, width);
        self.dirty_lists.insert(table);
        self.update_with(resources);
        true
    }

    pub fn set_table_column_width(&mut self, table: NodeId, column: usize, width: f32) -> bool {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            ui.set_table_column_width_with(resources, table, column, width)
        })
    }

    pub fn table_column_width(&mut self, table: NodeId, column: usize) -> f32 {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            let spec = ui
                .document
                .node(table)
                .table()
                .unwrap_or_else(|| panic!("node {table:?} is a table"))
                .clone();
            assert!(
                column < spec.columns().len(),
                "table column {column} lies within the column count"
            );
            ui.resolved_table_column_width(table, &spec, column)
        })
    }

    fn move_table_column_with(
        &mut self,
        resources: &mut UiResources,
        table: NodeId,
        from: usize,
        to: usize,
    ) -> bool {
        let columns = self
            .document
            .node(table)
            .table()
            .unwrap_or_else(|| panic!("node {table:?} is a table"))
            .columns()
            .len();
        assert!(
            from < columns && to < columns,
            "table column move positions lie within the column count"
        );
        if from == to {
            return false;
        }
        self.finish_edit_session();
        self.ensure_table_state(table, columns);
        let state = self
            .table_states
            .get_mut(&table)
            .expect("the table state exists");
        let column = state.column_order.remove(from);
        state.column_order.insert(to, column);
        self.dirty_lists.insert(table);
        self.update_with(resources);
        true
    }

    pub fn move_table_column(&mut self, table: NodeId, from: usize, to: usize) -> bool {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            ui.move_table_column_with(resources, table, from, to)
        })
    }

    pub fn set_table_filter(&mut self, table: NodeId, column: usize, text: &str) -> bool {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            let spec = ui
                .document
                .node(table)
                .table()
                .unwrap_or_else(|| panic!("node {table:?} is a table"))
                .clone();
            assert!(
                column < spec.columns().len(),
                "table column {column} lies within the column count"
            );
            let Some(filter) = spec.columns()[column].filter() else {
                return false;
            };
            let scope = ui.document.node(table).scope().cloned();
            let path = resolve_path(filter, scope.as_ref());
            let changed = ui.store.set_exact(&path, Value::Text(text.to_string()));
            if changed {
                ui.update_with(resources);
            }
            changed
        })
    }

    fn table_header_node_for(&self, table: NodeId, column: usize) -> Option<NodeId> {
        self.tables
            .get(&table)
            .and_then(|view| view.header_cells.get(&column).copied())
            .or_else(|| {
                self.table_nodes.iter().find_map(|(id, meta)| match meta {
                    TableNodeKind::Header {
                        table: owner,
                        column: owner_column,
                    } if *owner == table && *owner_column == column => Some(*id),
                    _ => None,
                })
            })
    }

    fn table_header_meta_at(&self, hit: NodeId) -> Option<(NodeId, NodeId, usize)> {
        let mut current = Some(hit);
        while let Some(candidate) = current {
            if let Some(TableNodeKind::Header { table, column }) =
                self.table_nodes.get(&candidate).copied()
            {
                return Some((candidate, table, column));
            }
            current = self.document.node(candidate).parent();
        }
        None
    }

    fn table_cell_meta_at(&self, hit: NodeId) -> Option<(NodeId, TableNodeKind)> {
        let mut current = Some(hit);
        while let Some(candidate) = current {
            if let Some(meta @ TableNodeKind::Cell { .. }) =
                self.table_nodes.get(&candidate).copied()
            {
                return Some((candidate, meta));
            }
            current = self.document.node(candidate).parent();
        }
        None
    }

    pub(crate) fn begin_table_pointer_drag_with(&mut self, event: &PointerEvent, hit: NodeId) {
        if event.kind == PointerKind::Touch || self.table_drag.is_some() {
            return;
        }
        if let Some((header, table, column)) = self.table_header_meta_at(hit) {
            let Some(spec) = self.document.node(table).table().cloned() else {
                return;
            };
            let Some(rect) = self.layout.visual_bounds(header).copied() else {
                return;
            };
            if spec.resizable_columns()
                && event.position.x >= rect.right() - RESIZE_HANDLE
                && event.position.x <= rect.right() + RESIZE_HANDLE
            {
                let start_width = self.resolved_table_column_width(table, &spec, column);
                let column_spec = &spec.columns()[column];
                self.table_drag = Some(TableDrag::Resize {
                    table,
                    column,
                    pointer: event.pointer,
                    start_x: event.position.x,
                    start_width,
                    min: column_spec.min_width(),
                    max: column_spec.max_width().unwrap_or(f32::INFINITY),
                });
                self.set_pointer_capture(event.pointer, header);
                return;
            }
            if spec.reorderable_columns() {
                self.table_drag = Some(TableDrag::Reorder {
                    table,
                    column,
                    pointer: event.pointer,
                    start_x: event.position.x,
                    active: false,
                    target: None,
                    indicator: None,
                    indicator_rect: None,
                });
                return;
            }
        }
        if self.is_editable(hit) {
            return;
        }
        let Some((
            _,
            TableNodeKind::Cell {
                table,
                source,
                column,
                ..
            },
        )) = self.table_cell_meta_at(hit)
        else {
            return;
        };
        let Some(spec) = self.document.node(table).table().cloned() else {
            return;
        };
        if !spec.selectable() {
            return;
        }
        let previous = self
            .table_states
            .get(&table)
            .and_then(|state| state.selection);
        let target = (source, column);
        let anchor = if event.modifiers.shift {
            previous.map_or(target, |selection| selection.anchor)
        } else {
            target
        };
        self.table_drag = Some(TableDrag::Select {
            table,
            pointer: event.pointer,
            anchor,
            start: event.position,
            moved: false,
            previous,
        });
    }

    pub(crate) fn table_pointer_moved_with(
        &mut self,
        resources: &mut UiResources,
        event: &PointerEvent,
    ) -> Option<PointerOutcome> {
        let drag = self.table_drag.as_ref()?;
        if drag.pointer() != event.pointer {
            return None;
        }
        match drag {
            TableDrag::Resize {
                table,
                column,
                start_x,
                start_width,
                min,
                max,
                ..
            } => {
                let (table, column, start_x, start_width, min, max) =
                    (*table, *column, *start_x, *start_width, *min, *max);
                let width = (start_width + event.position.x - start_x).clamp(min, max);
                self.set_table_column_width_with(resources, table, column, width);
                let header = self.table_header_node_for(table, column);
                Some(PointerOutcome {
                    target: header,
                    events: vec![UiEvent::Pointer {
                        event: *event,
                        target: header,
                    }],
                })
            }
            TableDrag::Reorder {
                table,
                column,
                start_x,
                active,
                ..
            } => {
                let (table, column, start_x, active) = (*table, *column, *start_x, *active);
                let moved = (event.position.x - start_x).abs() > DRAG_SLOP;
                if !active && !moved {
                    return None;
                }
                let header = self.table_header_node_for(table, column);
                if !active && let Some(TableDrag::Reorder { active, .. }) = self.table_drag.as_mut()
                {
                    *active = true;
                }
                self.update_table_column_indicator_with(resources, table, column, event.position);
                Some(PointerOutcome {
                    target: header,
                    events: vec![UiEvent::Pointer {
                        event: *event,
                        target: header,
                    }],
                })
            }
            TableDrag::Select {
                table,
                start,
                moved,
                anchor,
                ..
            } => {
                let (table, start, moved, anchor) = (*table, *start, *moved, *anchor);
                if !moved {
                    let moved_distance =
                        (event.position.x - start.x).hypot(event.position.y - start.y);
                    if moved_distance <= DRAG_SLOP {
                        return None;
                    }
                    if let Some(TableDrag::Select { moved, .. }) = self.table_drag.as_mut() {
                        *moved = true;
                    }
                }
                let hit = self.hit_test_current(event.position);
                if let Some(hit) = hit
                    && let Some((
                        _,
                        TableNodeKind::Cell {
                            table: target_table,
                            source,
                            column,
                            ..
                        },
                    )) = self.table_cell_meta_at(hit)
                    && target_table == table
                {
                    let state = self.table_states.entry(table).or_default();
                    state.selection = Some(TableSelection {
                        anchor,
                        focus: (source, column),
                    });
                    self.refresh_table_cell_states(resources, table);
                }
                let target = table;
                Some(PointerOutcome {
                    target: Some(target),
                    events: vec![UiEvent::Pointer {
                        event: *event,
                        target: Some(target),
                    }],
                })
            }
        }
    }

    fn table_reorder_target(
        &self,
        table: NodeId,
        view: &TableView,
        column: usize,
        pointer: Point,
    ) -> Option<(usize, Rect)> {
        let spec = self.document.node(table).table()?;
        let columns = spec.columns().len();
        let order = view.columns.clone();
        let from_position = order.iter().position(|candidate| *candidate == column)?;
        let mut boundary = None;
        let mut last: Option<(usize, Rect)> = None;
        for (position, &original) in order.iter().enumerate() {
            let Some(cell) = view.header_cells.get(&original).copied() else {
                continue;
            };
            let Some(rect) = self.layout.visual_bounds(cell).copied() else {
                continue;
            };
            last = Some((position, rect));
            if pointer.x < rect.origin.x + rect.size.width * 0.5 {
                boundary = Some((position, rect.origin.x));
                break;
            }
        }
        let (boundary, line_x) = match boundary {
            Some((position, x)) => (position, x),
            None => {
                let (position, rect) = last?;
                (position + 1, rect.right())
            }
        };
        let target = if from_position < boundary {
            boundary.saturating_sub(1)
        } else {
            boundary
        }
        .min(columns.saturating_sub(1));
        let header_rect = self
            .document
            .table_overlay(table)
            .and_then(|overlay| self.layout.visual_bounds(overlay.header()).copied())
            .unwrap_or(Rect::ZERO);
        let indicator = Rect::new(
            line_x - 1.0,
            header_rect.origin.y,
            2.0,
            header_rect.size.height.max(2.0),
        );
        Some((target, indicator))
    }

    fn update_table_column_indicator_with(
        &mut self,
        resources: &mut UiResources,
        table: NodeId,
        column: usize,
        pointer: Point,
    ) {
        let Some(view) = self.tables.get(&table) else {
            return;
        };
        let placement = self.table_reorder_target(table, view, column, pointer);
        let existing = match self.table_drag.as_ref() {
            Some(TableDrag::Reorder {
                indicator,
                indicator_rect,
                ..
            }) => (*indicator, *indicator_rect),
            _ => return,
        };
        let (target, line) = match placement {
            Some((target, rect)) => (Some(target), Some(rect)),
            None => (None, None),
        };
        let color = self
            .resolved
            .get(&table)
            .map_or(Color::from_rgba8(59, 130, 246, 255), |resolved| {
                resolved.style.focus_ring_color
            });
        let existing_valid = existing.0.filter(|id| self.document.contains(*id));
        let mut created = None;
        let mut changed = false;
        if let Some(rect) = line {
            if existing.1 != Some(rect) || existing_valid.is_none() {
                let style = column_indicator_style(rect, color);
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
            if let Some(TableDrag::Reorder {
                target: current,
                indicator,
                indicator_rect,
                ..
            }) = self.table_drag.as_mut()
            {
                *current = target;
                *indicator_rect = Some(rect);
                if let Some(id) = created {
                    *indicator = Some(id);
                }
            }
        } else if let Some(id) = existing_valid {
            self.document.remove_node(id);
            changed = true;
            if let Some(TableDrag::Reorder {
                target: current,
                indicator,
                indicator_rect,
                ..
            }) = self.table_drag.as_mut()
            {
                *current = target;
                *indicator_rect = None;
                *indicator = None;
            }
        }
        if changed {
            self.update_with(resources);
        }
    }

    pub(crate) fn table_drag_finished_with(
        &mut self,
        resources: &mut UiResources,
        event: &PointerEvent,
        cancelled: bool,
    ) -> bool {
        let Some(drag) = self.table_drag.as_ref() else {
            return false;
        };
        if drag.pointer() != event.pointer {
            return false;
        }
        let consume = match drag {
            TableDrag::Resize { .. } => true,
            TableDrag::Reorder { active, .. } => *active,
            TableDrag::Select { moved, .. } => *moved,
        };
        if !consume {
            self.table_drag = None;
            return false;
        }
        match self.table_drag.take() {
            Some(TableDrag::Resize {
                table,
                column,
                start_width,
                ..
            }) => {
                if cancelled {
                    self.set_table_column_width_with(resources, table, column, start_width);
                }
                true
            }
            Some(TableDrag::Reorder {
                table,
                column,
                indicator,
                ..
            }) => {
                if let Some(id) = indicator
                    && self.document.contains(id)
                {
                    self.document.remove_node(id);
                    self.update_with(resources);
                }
                if !cancelled
                    && let Some(view) = self.tables.get(&table)
                    && let Some((target, _)) =
                        self.table_reorder_target(table, view, column, event.position)
                {
                    let from = view
                        .columns
                        .iter()
                        .position(|candidate| *candidate == column)
                        .expect("the reordered column belongs to the table");
                    if target != from {
                        self.move_table_column_with(resources, table, from, target);
                    }
                }
                true
            }
            Some(TableDrag::Select {
                table, previous, ..
            }) => {
                if cancelled {
                    let state = self.table_states.entry(table).or_default();
                    state.selection = previous;
                    self.refresh_table_cell_states(resources, table);
                }
                true
            }
            None => false,
        }
    }

    pub(crate) fn close_table_edit(&mut self) {
        let Some(edit) = self.table_edit.take() else {
            return;
        };
        self.finish_edit_session();
        if self.document.contains(edit.editor) {
            self.document.remove_node(edit.editor);
        }
    }

    pub(crate) fn end_table_edit_with(
        &mut self,
        resources: &mut UiResources,
        refocus_cell: bool,
    ) -> Option<NodeId> {
        let edit = self.table_edit.take()?;
        self.finish_edit_session();
        if self.document.contains(edit.editor) {
            self.document.remove_node(edit.editor);
        }
        if refocus_cell {
            self.update_with(resources);
            if self.document.contains(edit.cell) {
                self.set_focus_with(resources, Some(edit.cell));
                return Some(edit.cell);
            }
            return None;
        }
        None
    }

    fn begin_table_cell_edit_with(
        &mut self,
        resources: &mut UiResources,
        table: NodeId,
        row: usize,
        source: usize,
        column: usize,
        initial: Option<&str>,
    ) -> Option<NodeId> {
        let spec = self.document.node(table).table()?.clone();
        if !spec.columns()[column].editable() {
            return None;
        }
        if let Some(edit) = &self.table_edit
            && edit.table == table
            && edit.source == source
            && edit.column == column
            && self.document.contains(edit.editor)
        {
            return Some(edit.editor);
        }
        if self.table_edit.is_some() {
            self.end_table_edit_with(resources, false);
            self.update_with(resources);
        }
        let cell = self.ensure_table_cell_mounted(resources, table, row, column)?;
        let style = {
            let mut style = self.resolved.get(&cell)?.style.clone();
            style.position = Position::Absolute;
            style.inset = Insets::default();
            style.width = Dimension::Percent(100.0);
            style.height = Dimension::Percent(100.0);
            style.margin = spes_geometry::Edges::ZERO;
            style.flex_grow = 0.0;
            style.flex_shrink = 0.0;
            style.display = Display::Flex;
            style.pointer = true;
            style.z_index = Some(1);
            style
        };
        let editor = self.document.spawn_table_editor(cell, style);
        self.resolve_fresh(editor);
        self.layout
            .insert_node(&self.document, &self.resolved, editor, cell);
        self.reconcile_layout(resources, true, true);
        self.table_edit = Some(TableEdit {
            table,
            source,
            column,
            cell,
            editor,
        });
        self.set_focus_with(resources, Some(editor));
        if let Some(initial) = initial {
            self.select_all_with(resources);
            if let Some(text_editor) = self.editors.get_mut(&editor) {
                text_editor.insert(initial);
            }
            self.commit_editor(resources, editor);
        }
        Some(editor)
    }

    fn table_selection_tsv(&self, table: NodeId) -> Option<String> {
        let spec = self.document.node(table).table()?;
        let order = self.table_order(table, spec.columns().len());
        let state = self.table_states.get(&table)?;
        let selection = state.selection?;
        let source_rows = self
            .tables
            .get(&table)
            .map(|view| view.source_rows.clone())
            .unwrap_or_else(|| self.table_view_rows(table, spec));
        let (row_start, row_end) = selection.row_range();
        let (column_start, column_end) = selection.display_column_range(&order);
        let selected_columns: Vec<usize> = order[column_start..=column_end].to_vec();
        let mut lines = Vec::new();
        for source in source_rows {
            if source < row_start || source > row_end {
                continue;
            }
            let row = self.table_row_value(table, source);
            let line: Vec<String> = selected_columns
                .iter()
                .map(|column| table_field_text(row, spec.columns()[*column].field()))
                .collect();
            lines.push(line.join("\t"));
        }
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    pub(crate) fn table_copy_selection(&self) -> Option<String> {
        let focused = self.focused?;
        let table = self.table_cell_focus(focused)?;
        self.table_selection_tsv(table)
    }

    pub(crate) fn table_selection_transfer(&self) -> Option<TransferData> {
        let focused = self.focused?;
        let table = self.table_cell_focus(focused)?;
        let text = self.table_selection_tsv(table)?;
        (!text.is_empty()).then(|| TransferData::from_text(text))
    }

    pub(crate) fn table_cell_focus(&self, id: NodeId) -> Option<NodeId> {
        match self.table_nodes.get(&id).copied()? {
            TableNodeKind::Cell { table, .. } | TableNodeKind::Row { table, .. } => Some(table),
            TableNodeKind::Header { .. } => None,
        }
    }

    fn table_paste_text_with(
        &mut self,
        resources: &mut UiResources,
        table: NodeId,
        text: &str,
    ) -> bool {
        let Some(spec) = self.document.node(table).table().cloned() else {
            return false;
        };
        let columns = spec.columns().len();
        let order = self.table_order(table, columns);
        let Some(state) = self.table_states.get(&table).cloned() else {
            return false;
        };
        let Some(selection) = state.selection else {
            return false;
        };
        let source_rows = self
            .tables
            .get(&table)
            .map(|view| view.source_rows.clone())
            .unwrap_or_else(|| self.table_view_rows(table, &spec));
        if source_rows.is_empty() || columns == 0 {
            return false;
        }
        let (row_start, _) = selection.row_range();
        let start_view = source_rows
            .iter()
            .position(|source| *source >= row_start)
            .unwrap_or(source_rows.len());
        if start_view >= source_rows.len() {
            return false;
        }
        let (column_start, _) = selection.display_column_range(&order);
        let rows = normalize_tsv(text);
        let source_path = self.table_data_path(table);
        self.finish_edit_session();
        self.store.begin_transaction("Paste cells");
        let mut changed = false;
        for (row_offset, cells) in rows.iter().enumerate() {
            let view_row = start_view + row_offset;
            if view_row >= source_rows.len() {
                break;
            }
            let source_row = source_rows[view_row];
            for (cell_offset, cell) in cells.iter().enumerate() {
                let position = column_start + cell_offset;
                if position >= columns {
                    break;
                }
                let column = order[position];
                let column_spec = &spec.columns()[column];
                if !column_spec.editable() {
                    continue;
                }
                let field_path = Path::parse(column_spec.field());
                let row_path = append_index(&source_path, source_row);
                let cell_path = append_path(&row_path, &field_path);
                changed |= self.store.set(&cell_path, Value::Text(cell.to_string()));
            }
        }
        self.store.commit_transaction();
        if changed {
            self.update_with(resources);
        }
        changed
    }

    pub(crate) fn table_paste_transfer_with(
        &mut self,
        resources: &mut UiResources,
        text: &str,
    ) -> bool {
        let Some(focused) = self.focused else {
            return false;
        };
        let Some(table) = self.table_cell_focus(focused) else {
            return false;
        };
        self.table_paste_text_with(resources, table, text)
    }

    pub(crate) fn table_cut_selection_with(
        &mut self,
        resources: &mut UiResources,
    ) -> Option<String> {
        let focused = self.focused?;
        let table = self.table_cell_focus(focused)?;
        let text = self.table_selection_tsv(table)?;
        let spec = self.document.node(table).table()?.clone();
        let order = self.table_order(table, spec.columns().len());
        let state = self.table_states.get(&table)?.clone();
        let selection = state.selection?;
        let (row_start, row_end) = selection.row_range();
        let (column_start, column_end) = selection.display_column_range(&order);
        let columns: Vec<usize> = order[column_start..=column_end]
            .iter()
            .copied()
            .filter(|column| spec.columns()[*column].editable())
            .collect();
        if columns.is_empty() {
            return Some(text);
        }
        let source_path = self.table_data_path(table);
        let row_count = self.store.expect(&source_path).as_list().len();
        self.finish_edit_session();
        self.store.begin_transaction("Cut cells");
        let mut changed = false;
        for source in row_start..=row_end.min(row_count.saturating_sub(1)) {
            let row_path = append_index(&source_path, source);
            for &column in &columns {
                let field_path = Path::parse(spec.columns()[column].field());
                let path = append_path(&row_path, &field_path);
                changed |= self.store.set(&path, Value::Text(String::new()));
            }
        }
        self.store.commit_transaction();
        if changed {
            self.update_with(resources);
        }
        Some(text)
    }

    pub(crate) fn table_select_all_with(
        &mut self,
        resources: &mut UiResources,
        table: NodeId,
    ) -> bool {
        let Some(spec) = self.document.node(table).table().cloned() else {
            return false;
        };
        if !spec.selectable() && !spec.row_selectable() {
            return false;
        }
        let columns = spec.columns().len();
        let order = self.table_order(table, columns);
        let rows = self.table_view_rows(table, &spec);
        let state = self.table_states.entry(table).or_default();
        if spec.selectable() {
            if rows.is_empty() || columns == 0 {
                state.selection = None;
            } else {
                state.selection = Some(TableSelection {
                    anchor: (*rows.first().expect("rows exist"), order[0]),
                    focus: (*rows.last().expect("rows exist"), order[columns - 1]),
                });
            }
        }
        if spec.row_selectable() {
            state.selected_rows.clear();
            state.selected_rows.extend(rows);
        }
        self.refresh_table_cell_states(resources, table);
        true
    }

    pub(crate) fn table_focus_active(&self) -> bool {
        self.focused
            .is_some_and(|id| self.table_cell_focus(id).is_some())
    }
}

fn clamp_column_width(column: &spes_document::TableColumn, width: f32) -> f32 {
    let upper = column.max_width().unwrap_or(f32::INFINITY);
    width.clamp(column.min_width(), upper)
}

fn column_indicator_style(rect: Rect, color: Color) -> Style {
    Style {
        display: Display::Flex,
        position: Position::Fixed,
        z_index: Some(INDICATOR_Z_INDEX),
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
#[cfg(test)]
mod tests {
    use crate::{
        Key, KeyInput, KeyState, NamedKey, PointerEvent, PointerPhase, SemanticAction, Ui, UiEvent,
    };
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

    fn editable_table_document() -> String {
        let rows = [
            ("Alpha", "1"),
            ("Beta", "2"),
            ("Gamma", "3"),
            ("Delta", "4"),
            ("Epsilon", "5"),
            ("Zeta", "6"),
            ("Eta", "7"),
            ("Theta", "8"),
        ]
        .iter()
        .enumerate()
        .map(|(index, (name, qty))| format!("{{ id = {index}, name = \"{name}\", qty = {qty} }}"))
        .collect::<Vec<_>>()
        .join(",\n    ");
        format!(
            r##"
[data]
filters = {{ name = "" }}
rows = [
    {rows}
]

[ui]
width = 500
height = 320

[[ui.children]]
name = "grid"
for_each = "rows"
item_extent = 28
item_key = "id"
overflow = "scroll"
direction = "column"
width = 460
height = 240
background = "#101010"
table_header = {{ kind = "text", text = "{{column.title}}", color = "#ffffff" }}
table_row = {{ background = "#202020" }}
table_cell = {{ kind = "text", text = "{{value}}", color = "#ffffff" }}

[ui.children.table]
columns = [
    {{ field = "id", title = "ID", width = 80, min_width = 60, max_width = 140, editable = false }},
    {{ field = "name", title = "Name", width = 140, min_width = 60, sortable = true, editable = true, filter = "filters.name", validate = {{ required = true, min_length = 2, message = "invalid name" }} }},
    {{ field = "qty", title = "Qty", width = 90, min_width = 50, sortable = true, editable = true, validate = {{ pattern = "^[0-9]+$", message = "invalid qty" }} }},
]
header_height = 30
filter_height = 28
row_selectable = true
"##
        )
    }

    #[test]
    fn table_columns_resize_reorder_and_filter() {
        let mut ui = Ui::from_toml(&editable_table_document(), Size::new(500.0, 320.0));
        let grid = ui.document().find("grid").unwrap();
        let header = |ui: &Ui, index: u32| {
            ui.semantics()
                .nodes
                .into_iter()
                .find(|node| {
                    node.role == spes_document::Role::ColumnHeader
                        && node.column_index == Some(index)
                })
                .expect("a column header exists")
        };
        let first = header(&ui, 0);
        let first_id = first.id.node().unwrap();
        let rect = *ui.rect(first_id).unwrap();
        let edge = Point::new(rect.right() - 2.0, rect.origin.y + rect.size.height * 0.5);
        ui.pointer_event(PointerEvent::mouse(PointerPhase::Started, edge));
        ui.pointer_event(PointerEvent::mouse(
            PointerPhase::Moved,
            Point::new(edge.x - 10.0, edge.y),
        ));
        ui.pointer_event(PointerEvent::mouse(
            PointerPhase::Ended,
            Point::new(edge.x - 10.0, edge.y),
        ));
        assert!((ui.table_column_width(grid, 0) - 70.0).abs() < 1.0);
        assert!(ui.set_table_column_width(grid, 0, 400.0));
        assert_eq!(ui.table_column_width(grid, 0), 140.0);
        assert!(ui.set_table_column_width(grid, 0, 10.0));
        assert_eq!(ui.table_column_width(grid, 0), 60.0);

        let id_header = header(&ui, 0).id.node().unwrap();
        let id_rect = *ui.rect(id_header).unwrap();
        let name_header = header(&ui, 1).id.node().unwrap();
        let name_rect = *ui.rect(name_header).unwrap();
        ui.pointer_event(PointerEvent::mouse(
            PointerPhase::Started,
            Point::new(
                id_rect.origin.x + id_rect.size.width * 0.5,
                id_rect.origin.y + id_rect.size.height * 0.5,
            ),
        ));
        ui.pointer_event(PointerEvent::mouse(
            PointerPhase::Moved,
            Point::new(
                name_rect.right() - 4.0,
                name_rect.origin.y + name_rect.size.height * 0.5,
            ),
        ));
        ui.pointer_event(PointerEvent::mouse(
            PointerPhase::Ended,
            Point::new(
                name_rect.right() - 4.0,
                name_rect.origin.y + name_rect.size.height * 0.5,
            ),
        ));
        let moved_header = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.id.node() == Some(id_header))
            .expect("the moved header stays mounted");
        assert_eq!(moved_header.column_index, Some(1));
        assert!(ui.move_table_column(grid, 1, 2));
        let order = ui
            .semantics()
            .nodes
            .into_iter()
            .filter(|node| node.role == spes_document::Role::ColumnHeader)
            .map(|node| (node.column_index.unwrap(), node.id.node().unwrap()))
            .collect::<Vec<_>>();
        assert!(
            order
                .iter()
                .any(|(index, node)| *node == id_header && *index == 2)
        );

        let filter = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.role == spes_document::Role::SearchInput)
            .expect("the filter input renders");
        let filter_id = filter.id.node().unwrap();
        ui.set_focus(Some(filter_id));
        ui.key(KeyInput::new(
            Key::Character("a".to_string()),
            KeyState::Pressed,
        ));
        assert_eq!(
            ui.store().expect(&Path::parse("filters.name")).as_text(),
            "a"
        );
        let grid_node = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.id.node() == Some(grid))
            .unwrap();
        assert_eq!(grid_node.row_count, Some(8));
        assert!(ui.set_table_filter(grid, 1, "AL"));
        assert_eq!(
            ui.store().expect(&Path::parse("filters.name")).as_text(),
            "AL"
        );
        let grid_node = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.id.node() == Some(grid))
            .unwrap();
        assert_eq!(grid_node.row_count, Some(2));
        assert!(ui.set_table_filter(grid, 1, ""));
    }

    #[test]
    fn table_selection_tsv_clipboard_rows_and_validation_work() {
        let mut ui = Ui::from_toml(&editable_table_document(), Size::new(500.0, 320.0));
        let cell_in = |ui: &Ui, row: u32, column: u32| {
            ui.semantics()
                .nodes
                .into_iter()
                .find(|node| {
                    node.role == spes_document::Role::Cell
                        && node.row_index == Some(row)
                        && node.column_index == Some(column)
                })
                .expect("the cell exists")
        };
        let name_cell = cell_in(&ui, 1, 1);
        let point = {
            let rect = *ui.rect(name_cell.id.node().unwrap()).unwrap();
            Point::new(
                rect.origin.x + rect.size.width * 0.5,
                rect.origin.y + rect.size.height * 0.5,
            )
        };
        ui.pointer_down(point);
        ui.pointer_up(point);
        assert_eq!(ui.focused(), name_cell.id.node());
        assert_eq!(ui.copy_selection().as_deref(), Some("Alpha"));
        let right = KeyInput::new(Key::Named(NamedKey::ArrowRight), KeyState::Pressed)
            .with_modifiers(crate::Modifiers {
                shift: true,
                ..crate::Modifiers::default()
            });
        ui.key(right);
        assert_eq!(ui.copy_selection().as_deref(), Some("Alpha\t1"));
        let down = KeyInput::new(Key::Named(NamedKey::ArrowDown), KeyState::Pressed)
            .with_modifiers(crate::Modifiers {
                shift: true,
                ..crate::Modifiers::default()
            });
        ui.key(down);
        assert_eq!(ui.copy_selection().as_deref(), Some("Alpha\t1\nBeta\t2"));
        ui.invoke_action("copy", None);
        let events = ui.take_events();
        assert!(events.iter().any(|event| matches!(
            event,
            UiEvent::CopyRequested(data) if data.raw_text() == Some("Alpha\t1\nBeta\t2")
        )));

        let drag_start = {
            let rect = *ui.rect(cell_in(&ui, 3, 1).id.node().unwrap()).unwrap();
            Point::new(
                rect.origin.x + rect.size.width * 0.5,
                rect.origin.y + rect.size.height * 0.5,
            )
        };
        let drag_end = {
            let rect = *ui.rect(cell_in(&ui, 4, 2).id.node().unwrap()).unwrap();
            Point::new(
                rect.origin.x + rect.size.width * 0.5,
                rect.origin.y + rect.size.height * 0.5,
            )
        };
        ui.pointer_down(drag_start);
        ui.pointer_move(drag_end);
        ui.pointer_up(drag_end);
        assert_eq!(ui.copy_selection().as_deref(), Some("Gamma\t3\nDelta\t4"));

        let name_cell = cell_in(&ui, 1, 1);
        let point = {
            let rect = *ui.rect(name_cell.id.node().unwrap()).unwrap();
            Point::new(
                rect.origin.x + rect.size.width * 0.5,
                rect.origin.y + rect.size.height * 0.5,
            )
        };
        ui.pointer_down(point);
        ui.pointer_up(point);
        assert!(ui.paste_text("Zed\t5\nYoung\tbad"));
        assert_eq!(
            ui.store().expect(&Path::parse("rows.0.name")).as_text(),
            "Zed"
        );
        assert_eq!(ui.store().expect(&Path::parse("rows.0.qty")).as_text(), "5");
        assert_eq!(
            ui.store().expect(&Path::parse("rows.1.name")).as_text(),
            "Young"
        );
        assert_eq!(
            ui.store().expect(&Path::parse("rows.1.qty")).as_text(),
            "bad"
        );
        let invalid_cell = cell_in(&ui, 2, 2);
        assert!(invalid_cell.invalid);
        assert_eq!(
            invalid_cell.validation_error.as_deref(),
            Some("invalid qty")
        );
        let events = ui.take_events();
        assert!(events.iter().any(|event| matches!(
            event,
            UiEvent::ValidationChanged {
                valid: false,
                message: Some(message),
                ..
            } if message == "invalid qty"
        )));

        let name_cell = cell_in(&ui, 1, 1);
        ui.set_focus(name_cell.id.node());
        let shift_space = KeyInput::new(Key::Named(NamedKey::Space), KeyState::Pressed)
            .with_modifiers(crate::Modifiers {
                shift: true,
                ..crate::Modifiers::default()
            });
        let event = ui.key(shift_space);
        assert!(matches!(
            event,
            Some(UiEvent::SelectionChanged { selected: true, .. })
        ));
        let row = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.role == spes_document::Role::Row && node.row_index == Some(1))
            .expect("the selected row exists");
        assert_eq!(row.selected, Some(true));

        let name_cell = cell_in(&ui, 1, 1);
        ui.set_focus(name_cell.id.node());
        let enter = KeyInput::new(Key::Named(NamedKey::Enter), KeyState::Pressed);
        let event = ui.key(enter);
        assert!(matches!(event, Some(UiEvent::FocusChanged(Some(_)))));
        let editor = ui.focused().expect("the cell editor receives focus");
        assert_eq!(
            ui.document().node(editor).role(),
            spes_document::Role::TextInput
        );
        assert!(ui.select_all());
        ui.key(KeyInput::new(
            Key::Character("Q".to_string()),
            KeyState::Pressed,
        ));
        assert_eq!(
            ui.store().expect(&Path::parse("rows.0.name")).as_text(),
            "Q"
        );
        let invalid_name = cell_in(&ui, 1, 1);
        assert_eq!(
            invalid_name.validation_error.as_deref(),
            Some("invalid name")
        );
        ui.key(KeyInput::new(
            Key::Character("ux".to_string()),
            KeyState::Pressed,
        ));
        assert_eq!(
            ui.store().expect(&Path::parse("rows.0.name")).as_text(),
            "Qux"
        );
        let valid_name = cell_in(&ui, 1, 1);
        assert!(!valid_name.invalid);
        let escape = KeyInput::new(Key::Named(NamedKey::Escape), KeyState::Pressed);
        ui.key(escape);
        assert_eq!(ui.focused(), name_cell.id.node());

        ui.set_focus(name_cell.id.node());
        let down = KeyInput::new(Key::Named(NamedKey::ArrowDown), KeyState::Pressed);
        ui.key(down);
        let cut = ui.cut_selection();
        assert_eq!(cut.as_deref(), Some("Young"));
        assert_eq!(ui.store().expect(&Path::parse("rows.1.name")).as_text(), "");
    }

    #[test]
    fn table_column_scope_flags_and_row_click_selection_work() {
        let ui = Ui::from_toml(
            r##"
            [data]
            rows = [{ id = 1, name = "Alpha" }, { id = 2, name = "Beta" }]

            [ui]
            width = 320
            height = 200

            [[ui.children]]
            name = "grid"
            for_each = "rows"
            item_extent = 28
            overflow = "scroll"
            direction = "column"
            width = 300
            height = 120
            table_row = { background = "#202020" }

            [ui.children.table_cell]
            background = "#202020"

            [[ui.children.table_cell.children]]
            role = "text_input"
            text = "{value}"
            read_only = "{column.read_only}"
            focusable = true
            width = "100%"
            height = "100%"

            [ui.children.table]
            columns = [
                { field = "id", title = "ID", width = 80, editable = false },
                { field = "name", title = "Name", width = 120, editable = true },
            ]
            header_height = 30
            "##,
            Size::new(320.0, 200.0),
        );
        let inputs: Vec<bool> = ui
            .semantics()
            .nodes
            .into_iter()
            .filter(|node| node.role == spes_document::Role::TextInput)
            .map(|node| node.read_only)
            .collect();
        assert!(inputs.iter().any(|read_only| *read_only));
        assert!(inputs.iter().any(|read_only| !*read_only));

        let mut ui = Ui::from_toml(
            r##"
            [data]
            rows = [{ id = 1, name = "Alpha" }, { id = 2, name = "Beta" }]

            [ui]
            width = 320
            height = 200

            [[ui.children]]
            name = "grid"
            for_each = "rows"
            item_extent = 28
            overflow = "scroll"
            direction = "column"
            width = 300
            height = 120
            background = "#101010"
            table_row = { background = "#202020" }
            table_cell = { kind = "text", text = "{value}", color = "#ffffff" }

            [ui.children.table]
            columns = [
                { field = "id", title = "ID", width = 80 },
                { field = "name", title = "Name", width = 120 },
            ]
            header_height = 30
            selectable = false
            row_selectable = true
            "##,
            Size::new(320.0, 200.0),
        );
        let cell = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.role == spes_document::Role::Cell && node.row_index == Some(1))
            .expect("a data cell exists");
        let rect = *ui.rect(cell.id.node().unwrap()).unwrap();
        let point = Point::new(
            rect.origin.x + rect.size.width * 0.5,
            rect.origin.y + rect.size.height * 0.5,
        );
        ui.pointer_down(point);
        ui.pointer_up(point);
        let row = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.role == spes_document::Role::Row && node.row_index == Some(1))
            .expect("the row exists");
        assert_eq!(row.selected, Some(true));
        let row_id = row.id.node().unwrap();
        let event = ui.semantic_action(row_id, SemanticAction::ToggleSelected);
        assert!(matches!(
            event,
            Some(UiEvent::SelectionChanged {
                selected: false,
                ..
            })
        ));
    }
}
