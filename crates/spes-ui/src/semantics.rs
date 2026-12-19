use crate::scroll::ScrollState;
use spes_color::Color;
use spes_data::{Store, resolve_path};
use spes_document::{
    Binding, Direction, Document, LiveRegion, NodeId, NodeKind, NumericValue, Overflow, PopupKind,
    ResolvedNode, Role, SemanticMode, SortDirection, TextDirection, Visibility,
};
use spes_geometry::{Point, Rect, Size, Transform};
use spes_layout::LayoutEngine;
use spes_text::{
    RichDocumentLayout, RichOutlineKind, RichTextEditor, TextEditor, TextEngine, TextFormat,
    TextRunFragment, layout_text_accessibility, rich_semantic_text,
};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

pub(crate) fn masked_text(content: &str) -> String {
    spes_text::mask_text(content)
}

fn masked_byte_offset(content: &str, offset: usize) -> usize {
    let offset = offset.min(content.len());
    let clusters = content
        .grapheme_indices(true)
        .take_while(|(start, _)| *start < offset)
        .count();
    clusters * spes_text::MASK_CHARACTER.len()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SemanticId {
    Node(NodeId),
    Rich { editor: NodeId, key: u64 },
}

impl SemanticId {
    pub fn node(self) -> Option<NodeId> {
        match self {
            Self::Node(id) => Some(id),
            Self::Rich { .. } => None,
        }
    }
}

impl From<NodeId> for SemanticId {
    fn from(id: NodeId) -> Self {
        Self::Node(id)
    }
}

impl PartialEq<NodeId> for SemanticId {
    fn eq(&self, other: &NodeId) -> bool {
        *self == SemanticId::Node(*other)
    }
}

impl PartialEq<SemanticId> for NodeId {
    fn eq(&self, other: &SemanticId) -> bool {
        *other == SemanticId::Node(*self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SemanticsTextSelection {
    pub anchor: usize,
    pub focus: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RichNavigation {
    NextHeading,
    PreviousHeading,
    NextList,
    PreviousList,
    NextTable,
    PreviousTable,
    NextLink,
    PreviousLink,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReorderDirection {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReorderOptions {
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
}

impl ReorderOptions {
    pub fn is_empty(self) -> bool {
        !self.up && !self.down && !self.left && !self.right
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SemanticAction {
    Click,
    Expand,
    Collapse,
    ShowContextMenu,
    Focus,
    Blur,
    ScrollUp,
    ScrollDown,
    ScrollLeft,
    ScrollRight,
    ScrollIntoView,
    SetScrollOffset(Point),
    SetValue(String),
    Increment,
    Decrement,
    SetNumericValue(f64),
    SetTextSelection { anchor: usize, focus: usize },
    ReplaceSelectedText(String),
    SelectAll,
    ClearSelection,
    CopySelection,
    CutSelection,
    Select,
    ToggleSelected,
    Sort,
    Reorder(ReorderDirection),
    RichNavigate(RichNavigation),
}

#[derive(Clone, Debug, PartialEq)]
pub struct SemanticsTextRun {
    pub value: String,
    pub bounds: Rect,
    pub rtl: bool,
    pub format: TextFormat,
    pub background: Option<Color>,
    pub character_lengths: Vec<u8>,
    pub character_positions: Vec<f32>,
    pub character_widths: Vec<f32>,
    pub word_starts: Vec<u8>,
    pub source: Range<usize>,
    pub line: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SemanticsNode {
    pub id: SemanticId,
    pub parent: Option<SemanticId>,
    pub role: Role,
    pub label: Option<String>,
    pub value: Option<String>,
    pub description: Option<String>,
    pub placeholder: Option<String>,
    pub tooltip: Option<String>,
    pub labelled_by: Vec<SemanticId>,
    pub described_by: Vec<SemanticId>,
    pub controls: Vec<SemanticId>,
    pub owns: Vec<SemanticId>,
    pub active_descendant: Option<SemanticId>,
    pub error_message: Option<SemanticId>,
    pub text_selection: Option<SemanticsTextSelection>,
    pub text_direction: TextDirection,
    pub text_runs: Vec<SemanticsTextRun>,
    pub bounds: Rect,
    pub hidden: bool,
    pub modal: bool,
    pub disabled: bool,
    pub invalid: bool,
    pub validation_error: Option<String>,
    pub required: bool,
    pub read_only: bool,
    pub checked: Option<bool>,
    pub selected: Option<bool>,
    pub expanded: Option<bool>,
    pub numeric: Option<NumericValue>,
    pub value_writable: bool,
    pub date_writable: bool,
    pub time_writable: bool,
    pub orientation: Option<Direction>,
    pub multiselectable: bool,
    pub selectable: bool,
    pub position_in_set: Option<u32>,
    pub size_of_set: Option<u32>,
    pub level: Option<u32>,
    pub row_index: Option<u32>,
    pub column_index: Option<u32>,
    pub row_count: Option<u32>,
    pub column_count: Option<u32>,
    pub sort_direction: Option<SortDirection>,
    pub reorder: Option<ReorderOptions>,
    pub has_popup: Option<PopupKind>,
    pub popup_for: Option<SemanticId>,
    pub access_key: Option<String>,
    pub keyboard_shortcut: Option<String>,
    pub context_menu: bool,
    pub live: LiveRegion,
    pub focusable: bool,
    pub focused: bool,
    pub clickable: bool,
    pub editable: bool,
    pub rich: bool,
    pub scrollable: bool,
    pub scroll: Point,
    pub scroll_limit: Size,
    pub children: Vec<SemanticId>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Semantics {
    pub root: SemanticId,
    pub focus: Option<SemanticId>,
    pub nodes: Vec<SemanticsNode>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectSemantics {
    pub select: NodeId,
    pub panel: NodeId,
    pub active: Option<NodeId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateSemantics {
    pub input: NodeId,
    pub panel: NodeId,
    pub active: Option<NodeId>,
}

struct Builder<'a> {
    document: &'a Document,
    store: &'a Store,
    resolved: &'a HashMap<NodeId, ResolvedNode>,
    rank: HashMap<NodeId, usize>,
    layout: &'a LayoutEngine,
    scrolls: &'a HashMap<NodeId, ScrollState>,
    editors: &'a HashMap<NodeId, TextEditor>,
    rich_editors: &'a HashMap<NodeId, RichTextEditor>,
    text: &'a mut TextEngine,
    focused: Option<NodeId>,
    modal: Option<NodeId>,
    overlay: Option<NodeId>,
    select: Option<SelectSemantics>,
    date: Option<DateSemantics>,
    popup_kinds: HashMap<NodeId, PopupKind>,
    color_scheme: spes_document::ColorScheme,
    nodes: Vec<SemanticsNode>,
}

pub struct SemanticsInput<'a> {
    pub document: &'a Document,
    pub store: &'a Store,
    pub resolved: &'a HashMap<NodeId, ResolvedNode>,
    pub layout: &'a LayoutEngine,
    pub focused: Option<NodeId>,
    pub color_scheme: spes_document::ColorScheme,
    pub scrolls: &'a HashMap<NodeId, ScrollState>,
    pub editors: &'a HashMap<NodeId, TextEditor>,
    pub rich_editors: &'a HashMap<NodeId, RichTextEditor>,
    pub overlay: Option<NodeId>,
    pub select: Option<SelectSemantics>,
    pub date: Option<DateSemantics>,
}

fn visible_in_tree(
    document: &Document,
    resolved: &HashMap<NodeId, ResolvedNode>,
    id: NodeId,
) -> bool {
    if !resolved.get(&id).is_some_and(ResolvedNode::is_shown) {
        return false;
    }
    let mut current = document.node(id).parent();
    while let Some(candidate) = current {
        let Some(value) = resolved.get(&candidate) else {
            return false;
        };
        if !value.is_rendered() {
            return false;
        }
        current = document.node(candidate).parent();
    }
    true
}

fn active_modal(document: &Document, resolved: &HashMap<NodeId, ResolvedNode>) -> Option<NodeId> {
    spes_document::paint_order(document, resolved)
        .into_iter()
        .rev()
        .find(|id| {
            resolved.get(id).is_some_and(|value| value.modal)
                && visible_in_tree(document, resolved, *id)
        })
}

fn is_within(document: &Document, ancestor: NodeId, id: NodeId) -> bool {
    let mut current = Some(id);
    while let Some(candidate) = current {
        if candidate == ancestor {
            return true;
        }
        current = document.node(candidate).parent();
    }
    false
}

pub fn build(input: SemanticsInput<'_>, text: &mut TextEngine) -> Semantics {
    let SemanticsInput {
        document,
        store,
        resolved,
        layout,
        focused,
        color_scheme,
        scrolls,
        editors,
        rich_editors,
        overlay,
        select,
        date,
    } = input;
    let modal = active_modal(document, resolved);
    let rank = spes_document::paint_order(document, resolved)
        .into_iter()
        .enumerate()
        .map(|(index, id)| (id, index))
        .collect();
    let mut popup_kinds = HashMap::new();
    for id in document.preorder() {
        if let Some(spec) = document.node(id).popover()
            && let Some(anchor) = document.find(spec.anchor())
        {
            popup_kinds.insert(anchor, spes_document::popup_kind(document.node(id).role()));
        }
    }
    let mut builder = Builder {
        document,
        store,
        resolved,
        rank,
        layout,
        scrolls,
        editors,
        rich_editors,
        text,
        focused,
        modal,
        overlay,
        select,
        date,
        popup_kinds,
        color_scheme,
        nodes: Vec::new(),
    };
    let root = builder
        .visit(document.root(), None, true)
        .expect("the root is always part of the semantics tree");
    annotate(&mut builder.nodes);
    resolve_relations(&mut builder.nodes, document);
    apply_select_semantics(&mut builder.nodes, select);
    apply_date_semantics(&mut builder.nodes, date);
    Semantics {
        root,
        focus: focused.map(SemanticId::Node),
        nodes: builder.nodes,
    }
}

fn apply_select_semantics(nodes: &mut [SemanticsNode], select: Option<SelectSemantics>) {
    let Some(select) = select else {
        return;
    };
    let panel = SemanticId::Node(select.panel);
    let active = select.active.map(SemanticId::Node);
    let present: HashSet<SemanticId> = nodes.iter().map(|node| node.id).collect();
    for node in nodes.iter_mut() {
        if node.id != SemanticId::Node(select.select) {
            continue;
        }
        if present.contains(&panel) && !node.controls.contains(&panel) {
            node.controls.push(panel);
        }
        if let Some(active) = active
            && present.contains(&active)
        {
            node.active_descendant = Some(active);
        }
    }
}

fn apply_date_semantics(nodes: &mut [SemanticsNode], date: Option<DateSemantics>) {
    let Some(date) = date else {
        return;
    };
    let panel = SemanticId::Node(date.panel);
    let active = date.active.map(SemanticId::Node);
    let present: HashSet<SemanticId> = nodes.iter().map(|node| node.id).collect();
    for node in nodes.iter_mut() {
        if node.id != SemanticId::Node(date.input) {
            continue;
        }
        if present.contains(&panel) && !node.controls.contains(&panel) {
            node.controls.push(panel);
        }
        if let Some(active) = active
            && present.contains(&active)
        {
            node.active_descendant = Some(active);
        }
    }
}

fn resolve_relations(nodes: &mut [SemanticsNode], document: &Document) {
    let present: HashMap<NodeId, SemanticId> = nodes
        .iter()
        .filter_map(|node| node.id.node().map(|id| (id, node.id)))
        .collect();
    for node in nodes.iter_mut() {
        let Some(id) = node.id.node() else {
            continue;
        };
        let source = document.node(id);
        let resolve = |name: &str| -> Option<SemanticId> {
            let target = document.find(name).unwrap_or_else(|| {
                panic!("the accessibility reference {name:?} names a document node")
            });
            present.get(&target).copied()
        };
        node.labelled_by = source
            .labelled_by()
            .iter()
            .filter_map(|name| resolve(name))
            .collect();
        node.described_by = source
            .described_by()
            .iter()
            .filter_map(|name| resolve(name))
            .collect();
        node.controls = source
            .controls()
            .iter()
            .filter_map(|name| resolve(name))
            .collect();
        node.owns = source
            .owns()
            .iter()
            .filter_map(|name| resolve(name))
            .collect();
        node.active_descendant = source.active_descendant().and_then(resolve);
        node.error_message = source.error_message().and_then(resolve);
    }
}

fn outline_text(layout: &RichDocumentLayout, leaves: std::ops::Range<usize>) -> String {
    leaves
        .filter_map(|index| layout.leaves.get(index))
        .map(|leaf| leaf.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn outline_role(kind: &RichOutlineKind) -> Role {
    match kind {
        RichOutlineKind::Paragraph | RichOutlineKind::CodeBlock => Role::Paragraph,
        RichOutlineKind::Heading(_) => Role::Heading,
        RichOutlineKind::List { .. } => Role::List,
        RichOutlineKind::ListItem => Role::ListItem,
        RichOutlineKind::Table => Role::Table,
        RichOutlineKind::TableRow => Role::Row,
        RichOutlineKind::TableCell { header: true } => Role::ColumnHeader,
        RichOutlineKind::TableCell { header: false } => Role::Cell,
        RichOutlineKind::Quote => Role::Group,
        RichOutlineKind::Link { .. } => Role::Link,
    }
}

fn outline_focusable(kind: &RichOutlineKind) -> bool {
    matches!(
        kind,
        RichOutlineKind::Paragraph
            | RichOutlineKind::Heading(_)
            | RichOutlineKind::CodeBlock
            | RichOutlineKind::TableCell { .. }
            | RichOutlineKind::Link { .. }
    )
}

fn annotate(nodes: &mut [SemanticsNode]) {
    let index: HashMap<SemanticId, usize> = nodes
        .iter()
        .enumerate()
        .map(|(position, node)| (node.id, position))
        .collect();
    for position in 0..nodes.len() {
        if nodes[position].role == Role::TreeItem && nodes[position].level.is_none() {
            let mut level = 0u32;
            let mut parent = nodes[position].parent;
            while let Some(id) = parent {
                let parent_position = index[&id];
                let parent_node = &nodes[parent_position];
                if parent_node.role == Role::TreeItem {
                    level += 1;
                }
                parent = parent_node.parent;
            }
            nodes[position].level = Some(level);
        }
    }
    let mut positions: Vec<(usize, u32)> = Vec::new();
    let mut sizes: Vec<(usize, u32)> = Vec::new();
    for position in 0..nodes.len() {
        let node = &nodes[position];
        let item_role = match node.role {
            Role::List => Some(Role::ListItem),
            Role::Tree | Role::TreeItem => Some(Role::TreeItem),
            Role::TabList => Some(Role::Tab),
            _ => None,
        };
        if let Some(item_role) = item_role {
            let items: Vec<usize> = node
                .children
                .iter()
                .filter_map(|child| index.get(child).copied())
                .filter(|child| nodes[*child].role == item_role)
                .collect();
            if !items.is_empty() {
                sizes.push((position, items.len() as u32));
                for (item_position, child_position) in items.into_iter().enumerate() {
                    positions.push((child_position, item_position as u32));
                }
            }
        }
    }
    for (position, size) in sizes {
        if nodes[position].size_of_set.is_none() {
            nodes[position].size_of_set = Some(size);
        }
    }
    for (position, item_position) in positions {
        if nodes[position].position_in_set.is_none() {
            nodes[position].position_in_set = Some(item_position);
        }
    }
    let mut row_updates: Vec<(usize, u32)> = Vec::new();
    let mut cell_updates: Vec<(usize, u32, u32)> = Vec::new();
    let mut table_updates: Vec<(usize, u32, u32)> = Vec::new();
    for position in 0..nodes.len() {
        if nodes[position].role != Role::Table {
            continue;
        }
        let rows: Vec<usize> = nodes[position]
            .children
            .iter()
            .filter_map(|child| index.get(child).copied())
            .filter(|child| nodes[*child].role == Role::Row)
            .collect();
        let mut column_count = 0u32;
        for row_position in &rows {
            let row_index = nodes[*row_position].row_index.unwrap_or_else(|| {
                rows.iter()
                    .position(|candidate| candidate == row_position)
                    .expect("the row belongs to the table") as u32
            });
            if nodes[*row_position].row_index.is_none() {
                row_updates.push((*row_position, row_index));
            }
            let cells: Vec<usize> = nodes[*row_position]
                .children
                .iter()
                .filter_map(|child| index.get(child).copied())
                .filter(|child| {
                    matches!(
                        nodes[*child].role,
                        Role::Cell | Role::ColumnHeader | Role::RowHeader
                    )
                })
                .collect();
            column_count = column_count.max(cells.len() as u32);
            for cell_position in cells {
                if nodes[cell_position].row_index.is_none()
                    || nodes[cell_position].column_index.is_none()
                {
                    let column_index = nodes[*row_position]
                        .children
                        .iter()
                        .filter_map(|child| index.get(child).copied())
                        .filter(|child| {
                            matches!(
                                nodes[*child].role,
                                Role::Cell | Role::ColumnHeader | Role::RowHeader
                            )
                        })
                        .position(|candidate| candidate == cell_position)
                        .expect("the cell belongs to the row")
                        as u32;
                    cell_updates.push((cell_position, row_index, column_index));
                }
            }
        }
        if nodes[position].row_count.is_none() || nodes[position].column_count.is_none() {
            table_updates.push((position, rows.len() as u32, column_count));
        }
    }
    for (position, row_index) in row_updates {
        nodes[position].row_index = Some(row_index);
    }
    for (position, row_index, column_index) in cell_updates {
        if nodes[position].row_index.is_none() {
            nodes[position].row_index = Some(row_index);
        }
        if nodes[position].column_index.is_none() {
            nodes[position].column_index = Some(column_index);
        }
    }
    for (position, row_count, column_count) in table_updates {
        if nodes[position].row_count.is_none() {
            nodes[position].row_count = Some(row_count);
        }
        if nodes[position].column_count.is_none() {
            nodes[position].column_count = Some(column_count);
        }
    }
    for position in 0..nodes.len() {
        let role = nodes[position].role;
        if !matches!(role, Role::Table | Role::Row) {
            continue;
        }
        let mut children = nodes[position].children.clone();
        children.sort_by_key(|child| {
            let Some(position) = index.get(child).copied() else {
                return u32::MAX;
            };
            if role == Role::Table {
                nodes[position].row_index.unwrap_or(u32::MAX)
            } else {
                nodes[position].column_index.unwrap_or(u32::MAX)
            }
        });
        nodes[position].children = children;
    }
}

fn transformed_bounds(transform: Transform, rect: Rect) -> Rect {
    let corners = [
        Point::new(rect.origin.x, rect.origin.y),
        Point::new(rect.right(), rect.origin.y),
        Point::new(rect.origin.x, rect.bottom()),
        Point::new(rect.right(), rect.bottom()),
    ];
    let mut left = f32::INFINITY;
    let mut top = f32::INFINITY;
    let mut right = f32::NEG_INFINITY;
    let mut bottom = f32::NEG_INFINITY;
    for corner in corners {
        let point = transform.apply(corner);
        left = left.min(point.x);
        top = top.min(point.y);
        right = right.max(point.x);
        bottom = bottom.max(point.y);
    }
    Rect::new(left, top, right - left, bottom - top)
}

fn convert_fragments(
    fragments: Vec<TextRunFragment>,
    source_offset: usize,
    line_offset: usize,
    origin: Point,
    transform: Transform,
) -> Vec<SemanticsTextRun> {
    fragments
        .into_iter()
        .map(|fragment| {
            let world = Rect::new(
                origin.x + fragment.bounds.origin.x,
                origin.y + fragment.bounds.origin.y,
                fragment.bounds.size.width,
                fragment.bounds.size.height,
            );
            SemanticsTextRun {
                value: fragment.value,
                bounds: transformed_bounds(transform, world),
                rtl: fragment.rtl,
                format: fragment.format,
                background: fragment.background,
                character_lengths: fragment.character_lengths,
                character_positions: fragment.character_positions,
                character_widths: fragment.character_widths,
                word_starts: fragment.word_starts,
                source: (source_offset + fragment.source.start)
                    ..(source_offset + fragment.source.end),
                line: line_offset + fragment.line,
            }
        })
        .collect()
}

#[derive(Clone, Copy)]
struct TextFrame {
    origin: Point,
    width: f32,
    transform: Transform,
}

fn plain_text_runs(
    engine: &mut TextEngine,
    content: &str,
    editor: Option<&TextEditor>,
    value: &ResolvedNode,
    base: &TextFormat,
    frame: TextFrame,
) -> Vec<SemanticsTextRun> {
    let TextFrame {
        origin,
        width,
        transform,
    } = frame;
    let spans: Vec<(String, TextFormat)> = if let Some(editor) = editor {
        let spans = editor.formatted_spans();
        if spans.is_empty() {
            vec![(content.to_string(), base.clone())]
        } else {
            spans
        }
    } else if !value.spans.is_empty() {
        value
            .spans
            .iter()
            .map(|span| {
                (
                    span.text.clone(),
                    spes_layout::text_format_with_patch(&value.style.text, &span.style),
                )
            })
            .collect()
    } else {
        vec![(content.to_string(), base.clone())]
    };
    let borrowed: Vec<(&str, &TextFormat)> = spans
        .iter()
        .map(|(text, format)| (text.as_str(), format))
        .collect();
    let layout = layout_text_accessibility(engine, &borrowed, Some(width));
    convert_fragments(layout.runs, 0, 0, origin, transform)
}

fn rich_text_runs(
    layout: &RichDocumentLayout,
    canonical: &str,
    base: &TextFormat,
    origin: Point,
    transform: Transform,
) -> Vec<SemanticsTextRun> {
    let leaf_count = layout.leaves.len();
    if leaf_count == 0 {
        assert!(
            canonical.is_empty(),
            "an empty rich layout represents an empty document"
        );
        return vec![SemanticsTextRun {
            value: String::new(),
            bounds: transformed_bounds(
                transform,
                Rect::new(origin.x, origin.y, 0.0, layout.size.height.max(1.0)),
            ),
            rtl: false,
            format: base.clone(),
            background: None,
            character_lengths: Vec::new(),
            character_positions: Vec::new(),
            character_widths: Vec::new(),
            word_starts: Vec::new(),
            source: 0..0,
            line: 0,
        }];
    }
    let mut runs = Vec::new();
    let mut cursor = 0usize;
    let mut line_base = 0usize;
    let mut reconstructed = String::new();
    for (index, leaf) in layout.leaves.iter().enumerate() {
        let accessibility = leaf.accessibility_layout();
        let mut fragments = accessibility.runs;
        for fragment in &mut fragments {
            fragment.source = (cursor + fragment.source.start)..(cursor + fragment.source.end);
        }
        let has_separator = index + 1 < leaf_count;
        if has_separator {
            let last = fragments
                .last_mut()
                .expect("a laid out rich leaf produces a text run");
            last.value.push('\n');
            last.character_lengths.push(1);
            last.character_positions.push(last.bounds.size.width);
            last.character_widths.push(0.0);
            last.source.end += 1;
        }
        let leaf_origin = Point::new(origin.x + leaf.origin.x, origin.y + leaf.origin.y);
        let leaf_runs = convert_fragments(fragments, 0, line_base, leaf_origin, transform);
        for run in &leaf_runs {
            reconstructed.push_str(&run.value);
        }
        runs.extend(leaf_runs);
        cursor += leaf.text.len() + usize::from(has_separator);
        line_base += accessibility.lines;
    }
    assert_eq!(
        reconstructed, canonical,
        "rich text runs reproduce the semantic document text"
    );
    runs
}

impl Builder<'_> {
    fn visit_into(
        &mut self,
        id: NodeId,
        parent: Option<SemanticId>,
        is_root: bool,
        output: &mut Vec<SemanticId>,
    ) {
        let mode = self.document.node(id).semantic_mode();
        if mode == SemanticMode::Hidden {
            return;
        }
        let value = self
            .resolved
            .get(&id)
            .unwrap_or_else(|| panic!("semantic wrapper {id:?} is resolved"));
        if !value.is_rendered() {
            return;
        }
        if self.modal.is_some_and(|modal| {
            !is_within(self.document, modal, id)
                && !is_within(self.document, id, modal)
                && !self
                    .overlay
                    .is_some_and(|overlay| is_within(self.document, overlay, id))
        }) && !is_root
        {
            return;
        }
        if mode == SemanticMode::Transparent || value.style.visibility != Visibility::Visible {
            let children = self.document.node(id).children().to_vec();
            for child in children {
                self.visit_into(child, parent, false, output);
            }
            return;
        }
        if let Some(semantic) = self.visit(id, parent, is_root) {
            output.push(semantic);
        }
    }

    fn reorder_options(&self, id: NodeId) -> Option<ReorderOptions> {
        let node = self.document.node(id);
        let parent = node.parent()?;
        let list = self.document.node(parent).parent()?;
        let list_node = self.document.node(list);
        let source = list_node.list_source()?;
        if self.document.list_content(list)? != parent || !list_node.reorderable() {
            return None;
        }
        let resolved = self.resolved.get(&list)?;
        if !resolved.is_shown() || resolved.disabled {
            return None;
        }
        let index = node.scope()?.index();
        let path = resolve_path(source, list_node.scope());
        let count = self.store.expect(&path).as_list().len();
        if index >= count {
            return None;
        }
        let options = crate::lists::reorder_options(
            count,
            index,
            list_node.list_columns(),
            resolved.style.direction,
        );
        (!options.is_empty()).then_some(options)
    }

    fn visit(
        &mut self,
        id: NodeId,
        parent: Option<SemanticId>,
        is_root: bool,
    ) -> Option<SemanticId> {
        let self_id = SemanticId::Node(id);
        let node = self.document.node(id);
        let value = self
            .resolved
            .get(&id)
            .unwrap_or_else(|| panic!("semantic node {id:?} is resolved"));
        let background = self.modal.is_some_and(|modal| {
            !is_within(self.document, modal, id)
                && !is_within(self.document, id, modal)
                && !self
                    .overlay
                    .is_some_and(|overlay| is_within(self.document, overlay, id))
        });
        if background && !is_root {
            return None;
        }
        let hidden = !value.is_rendered() || value.style.visibility != Visibility::Visible;
        if hidden && !is_root {
            return None;
        }
        let role = node.role();
        let mut children = Vec::new();
        let collapsed = role == Role::TreeItem && value.expanded == Some(false);
        if value.is_rendered() && !collapsed {
            for child in node.children() {
                self.visit_into(*child, Some(self_id), false, &mut children);
            }
            children.sort_by_key(|id| match *id {
                SemanticId::Node(node) => self.rank.get(&node).copied().unwrap_or(usize::MAX),
                SemanticId::Rich { .. } => usize::MAX,
            });
        }
        let editable = role.is_text_input();
        let value_bearing = matches!(
            role,
            Role::Slider
                | Role::SpinButton
                | Role::Progress
                | Role::Meter
                | Role::ComboBox
                | Role::Select
                | Role::DateInput
                | Role::TimeInput
                | Role::DateTimeInput
        );
        let numeric = value.numeric;
        let value_writable = numeric.is_some()
            && role.is_range_interactive()
            && !value.disabled
            && !value.read_only
            && matches!(node.value_binding(), Some(Binding::Path(_)));
        let date_writable = role.is_date_input()
            && !value.disabled
            && !value.read_only
            && matches!(node.value_binding(), Some(Binding::Path(_)));
        let time_writable = matches!(role, Role::TimeInput | Role::DateTimeInput)
            && !value.disabled
            && !value.read_only
            && matches!(node.value_binding(), Some(Binding::Path(_)));
        let orientation = (role == Role::Slider).then_some(value.style.direction);
        let label = value.label.clone().or_else(|| {
            if editable || value_bearing {
                None
            } else {
                match node.kind() {
                    NodeKind::Text => value.text.clone(),
                    NodeKind::Container if role != Role::Generic => {
                        let mut text = String::new();
                        self.collect_text(id, &mut text);
                        (!text.is_empty()).then_some(text)
                    }
                    NodeKind::Container => None,
                }
            }
        });
        let editor = if editable {
            self.editors.get(&id)
        } else {
            None
        };
        let rich_editor = if editable {
            self.rich_editors.get(&id)
        } else {
            None
        };
        let rich_document = if editable {
            rich_editor
                .map(RichTextEditor::document)
                .or(value.document.as_ref())
        } else {
            value.document.as_ref()
        };
        let password = role.is_password();
        let plain_content = if editable {
            editor.map_or_else(
                || value.text.clone().unwrap_or_default(),
                |editor| editor.content().to_string(),
            )
        } else {
            String::new()
        };
        let node_value = if editable && password {
            Some(masked_text(&plain_content))
        } else if editable {
            Some(if let Some(editor) = rich_editor {
                editor.semantic_text()
            } else if let Some(document) = rich_document {
                rich_semantic_text(document)
            } else {
                plain_content.clone()
            })
        } else if value_bearing {
            if role.is_select() {
                value
                    .select
                    .as_ref()
                    .map(|select| select.display().to_string())
                    .filter(|text| !text.is_empty())
            } else if role.is_date_input() {
                value
                    .date
                    .as_ref()
                    .and_then(|date| date.value())
                    .map(spes_data::format_date)
            } else if role.is_time_input() {
                value
                    .time
                    .as_ref()
                    .and_then(|time| time.value())
                    .map(spes_data::format_time)
            } else if role.is_datetime_input() {
                value
                    .datetime
                    .as_ref()
                    .and_then(|datetime| datetime.value())
                    .map(spes_data::format_datetime)
            } else {
                value.text.clone()
            }
        } else {
            None
        };
        let text_selection = if editable {
            if let Some(editor) = rich_editor {
                let (anchor, focus) = editor.selection_plain_offsets();
                Some(SemanticsTextSelection { anchor, focus })
            } else {
                let (anchor, focus) = editor.map_or_else(
                    || {
                        let end = plain_content.len();
                        (end, end)
                    },
                    TextEditor::selection_offsets,
                );
                if password {
                    Some(SemanticsTextSelection {
                        anchor: masked_byte_offset(&plain_content, anchor),
                        focus: masked_byte_offset(&plain_content, focus),
                    })
                } else {
                    Some(SemanticsTextSelection { anchor, focus })
                }
            }
        } else {
            None
        };
        let bounds = *self
            .layout
            .visual_bounds(id)
            .unwrap_or_else(|| panic!("semantic node {id:?} has layout bounds"));
        let scroll_state = self.scrolls.get(&id);
        let scrollable = value.style.overflow == Overflow::Scroll
            && scroll_state
                .is_some_and(|state| state.limit.width > 0.0 || state.limit.height > 0.0);
        let selectable = role.is_selectable() && !value.disabled;
        let actionable = value.is_shown()
            && !value.disabled
            && (value.style.pointer
                || editable
                || role.is_selectable()
                || role.is_toggle()
                || role.is_header()
                || role.is_select()
                || role.is_temporal_input()
                || role.is_link() && value.href.is_some()
                || role == Role::Option
                || (role == Role::TreeItem && value.expanded.is_some()));
        let rich_node = rich_document.is_some();
        let node_focusable = node.focusable() || editable;
        let base = spes_layout::text_format(&value.style.text);
        let rect = *self
            .layout
            .rect(id)
            .unwrap_or_else(|| panic!("rich semantic node {id:?} has a layout rect"));
        let editor_scroll = editor
            .map(TextEditor::scroll_y)
            .or_else(|| rich_editor.map(RichTextEditor::scroll_y))
            .unwrap_or(0.0);
        let origin = Point::new(
            rect.origin.x + value.style.border_width.left + value.style.padding.left,
            rect.origin.y + value.style.border_width.top + value.style.padding.top - editor_scroll,
        );
        let width = (rect.size.width
            - value.style.border_width.horizontal()
            - value.style.padding.horizontal())
        .max(1.0);
        let transform = self.layout.transform(id);
        let rich_layout = rich_document.map(|document| {
            spes_text::layout_rich_document_with_scheme(
                self.text,
                document,
                &base,
                width,
                self.color_scheme,
            )
        });
        if let Some(layout) = &rich_layout
            && !hidden
            && !collapsed
        {
            let mut ids: Vec<SemanticId> = Vec::with_capacity(layout.outline.len());
            let mut positions: Vec<usize> = Vec::with_capacity(layout.outline.len());
            let mut keys = HashSet::new();
            for outline in &layout.outline {
                assert!(
                    keys.insert(outline.key),
                    "rich outline node keys are unique"
                );
                let (label, description) = match &outline.kind {
                    RichOutlineKind::Link {
                        target,
                        leaf,
                        range,
                    } => {
                        let text = layout
                            .leaves
                            .get(*leaf)
                            .map(|leaf| leaf.text[range.clone()].to_string())
                            .unwrap_or_default();
                        ((!text.is_empty()).then_some(text), Some(target.clone()))
                    }
                    _ => {
                        let text = outline_text(layout, outline.leaves.clone());
                        ((!text.is_empty()).then_some(text), None)
                    }
                };
                let world = Rect::new(
                    origin.x + outline.rect.origin.x,
                    origin.y + outline.rect.origin.y,
                    outline.rect.size.width,
                    outline.rect.size.height,
                );
                let bounds = transformed_bounds(transform, world);
                let parent_id = outline.parent.map_or(self_id, |index| ids[index]);
                let rich_id = SemanticId::Rich {
                    editor: id,
                    key: outline.key,
                };
                let kind = &outline.kind;
                let role = outline_role(kind);
                let level = match kind {
                    RichOutlineKind::Heading(level) => Some(u32::from(*level)),
                    _ => None,
                };
                let semantic = SemanticsNode {
                    id: rich_id,
                    parent: Some(parent_id),
                    role,
                    label,
                    value: None,
                    description,
                    placeholder: None,
                    tooltip: value.tooltip.clone(),
                    labelled_by: Vec::new(),
                    described_by: Vec::new(),
                    controls: Vec::new(),
                    owns: Vec::new(),
                    active_descendant: None,
                    error_message: None,
                    text_selection: None,
                    text_direction: value.style.text.direction,
                    text_runs: Vec::new(),
                    bounds,
                    hidden: false,
                    modal: false,
                    disabled: value.disabled,
                    invalid: false,
                    validation_error: None,
                    required: false,
                    read_only: value.read_only,
                    checked: None,
                    selected: None,
                    expanded: None,
                    numeric: None,
                    value_writable: false,
                    date_writable: false,
                    time_writable: false,
                    orientation: None,
                    multiselectable: false,
                    selectable: false,
                    position_in_set: None,
                    size_of_set: None,
                    level,
                    row_index: None,
                    column_index: None,
                    row_count: None,
                    column_count: None,
                    sort_direction: None,
                    reorder: None,
                    has_popup: None,
                    popup_for: None,
                    access_key: None,
                    keyboard_shortcut: None,
                    context_menu: false,
                    live: LiveRegion::Off,
                    focusable: outline_focusable(kind) && node_focusable && !value.disabled,
                    focused: false,
                    clickable: matches!(kind, RichOutlineKind::Link { .. })
                        && node_focusable
                        && !value.disabled,
                    editable: false,
                    rich: false,
                    scrollable: false,
                    scroll: Point::ZERO,
                    scroll_limit: Size::ZERO,
                    children: Vec::new(),
                };
                let position = self.nodes.len();
                self.nodes.push(semantic);
                ids.push(rich_id);
                positions.push(position);
                match outline.parent {
                    Some(index) => self.nodes[positions[index]].children.push(rich_id),
                    None => children.push(rich_id),
                }
            }
        }
        let text_runs = if editable {
            if password {
                let masked = node_value.as_deref().unwrap_or("");
                let spans = [(masked.to_string(), base.clone())];
                let borrowed: Vec<(&str, &TextFormat)> = spans
                    .iter()
                    .map(|(text, format)| (text.as_str(), format))
                    .collect();
                let layout = layout_text_accessibility(self.text, &borrowed, Some(width));
                convert_fragments(layout.runs, 0, 0, origin, transform)
            } else if let Some(layout) = &rich_layout {
                rich_text_runs(
                    layout,
                    node_value.as_deref().unwrap_or(""),
                    &base,
                    origin,
                    transform,
                )
            } else {
                plain_text_runs(
                    self.text,
                    node_value.as_deref().unwrap_or(""),
                    editor,
                    value,
                    &base,
                    TextFrame {
                        origin,
                        width,
                        transform,
                    },
                )
            }
        } else {
            Vec::new()
        };
        let (row_index, column_index, row_count, column_count) = (
            value.row_index,
            value.column_index,
            value.row_count,
            value.column_count,
        );
        let description = value
            .description
            .clone()
            .or_else(|| (role == Role::Link).then(|| value.href.clone()).flatten());
        self.nodes.push(SemanticsNode {
            id: self_id,
            parent,
            role,
            label,
            value: node_value,
            description,
            placeholder: value.placeholder.clone(),
            tooltip: value.tooltip.clone(),
            labelled_by: Vec::new(),
            described_by: Vec::new(),
            controls: Vec::new(),
            owns: Vec::new(),
            active_descendant: None,
            error_message: None,
            text_selection,
            text_direction: value.style.text.direction,
            text_runs,
            bounds,
            hidden,
            modal: value.modal && self.modal == Some(id),
            disabled: value.disabled,
            invalid: value.validation_error.is_some(),
            validation_error: value.validation_error.clone(),
            required: value.required,
            read_only: value.read_only,
            checked: value.checked,
            selected: value.selected,
            expanded: if role.is_select() {
                Some(self.select.is_some_and(|select| select.select == id))
            } else if role.is_date_input() {
                Some(self.date.is_some_and(|date| date.input == id))
            } else if role.is_temporal_input() {
                None
            } else {
                value.expanded
            },
            numeric,
            value_writable,
            date_writable,
            time_writable,
            orientation,
            multiselectable: value.multiselectable,
            selectable,
            position_in_set: value.position_in_set,
            size_of_set: value.size_of_set,
            level: value.level,
            row_index,
            column_index,
            row_count,
            column_count,
            sort_direction: value.sort_direction,
            reorder: self.reorder_options(id),
            has_popup: self.popup_kinds.get(&id).copied().or_else(|| {
                if role.is_select() {
                    Some(PopupKind::Listbox)
                } else if role.is_date_input() {
                    Some(PopupKind::Dialog)
                } else {
                    node.has_popup().then_some(PopupKind::Menu)
                }
            }),
            popup_for: node
                .popup_for()
                .or_else(|| {
                    node.popover()
                        .and_then(|spec| self.document.find(spec.anchor()))
                })
                .map(SemanticId::Node),
            access_key: node.access_key().map(str::to_string),
            keyboard_shortcut: node.keyboard_shortcut().map(str::to_string),
            context_menu: node.context_menu().is_some() && !value.disabled,
            live: value.live,
            focusable: node_focusable,
            focused: self.focused == Some(id),
            clickable: actionable,
            editable,
            rich: rich_node,
            scrollable,
            scroll: scroll_state.map_or(Point::ZERO, |state| state.offset),
            scroll_limit: scroll_state.map_or(Size::ZERO, |state| state.limit),
            children,
        });
        Some(self_id)
    }

    fn collect_text(&self, id: NodeId, output: &mut String) {
        let node = self.document.node(id);
        let value = self
            .resolved
            .get(&id)
            .unwrap_or_else(|| panic!("text node {id:?} is resolved"));
        if !value.is_rendered() {
            return;
        }
        if value.is_shown() {
            if node.kind() == NodeKind::Text {
                if let Some(text) = value.text.as_deref() {
                    if !output.is_empty() {
                        output.push(' ');
                    }
                    output.push_str(text);
                }
                return;
            }
            if let Some(label) = value.label.as_deref() {
                if !output.is_empty() {
                    output.push(' ');
                }
                output.push_str(label);
                return;
            }
        }
        for child in node.children() {
            self.collect_text(*child, output);
        }
    }
}
