use accesskit::{
    Action, ActionData, Color as AccessColor, CustomAction, HasPopup, Live, Node,
    NodeId as AccessNodeId, Orientation as AccessOrientation, Rect as AccessRect,
    Role as AccessRole, SortDirection as AccessSortDirection, TextAlign as AccessTextAlign,
    TextDecoration as AccessTextDecoration, TextDecorationStyle,
    TextDirection as AccessTextDirection, TextPosition, TextSelection, Toggled, TreeId, TreeInfo,
    TreeUpdate,
};
use spes_document::{Direction, LiveRegion, NodeId, Role, SortDirection};
use spes_geometry::{Point, Rect};
use spes_text::{FontStyle, TextAlign, TextFormat, UnderlineStyle};
use spes_ui::{
    PopupKind, ReorderDirection, RichNavigation, SemanticAction, SemanticId, Semantics,
    SemanticsNode, SemanticsTextRun,
};
use std::collections::HashMap;

const TEXT_RUN_TAG: u64 = (1u64 << 63) | (1u64 << 62);
const HASH_MASK: u64 = (1u64 << 62) - 1;

const CUSTOM_ACTION_TOGGLE_SELECTION: i32 = 1;
const CUSTOM_ACTION_SORT: i32 = 2;
const CUSTOM_ACTION_NEXT_HEADING: i32 = 3;
const CUSTOM_ACTION_PREVIOUS_HEADING: i32 = 4;
const CUSTOM_ACTION_NEXT_LIST: i32 = 5;
const CUSTOM_ACTION_PREVIOUS_LIST: i32 = 6;
const CUSTOM_ACTION_NEXT_TABLE: i32 = 7;
const CUSTOM_ACTION_PREVIOUS_TABLE: i32 = 8;
const CUSTOM_ACTION_NEXT_LINK: i32 = 9;
const CUSTOM_ACTION_PREVIOUS_LINK: i32 = 10;
const CUSTOM_ACTION_MOVE_UP: i32 = 11;
const CUSTOM_ACTION_MOVE_DOWN: i32 = 12;
const CUSTOM_ACTION_MOVE_LEFT: i32 = 13;
const CUSTOM_ACTION_MOVE_RIGHT: i32 = 14;
const CUSTOM_ACTION_SELECT_ALL: i32 = 15;
const CUSTOM_ACTION_CLEAR_SELECTION: i32 = 16;
const CUSTOM_ACTION_COPY_SELECTION: i32 = 17;
const CUSTOM_ACTION_CUT_SELECTION: i32 = 18;

#[derive(Clone, Debug)]
struct RunTarget {
    grapheme_start: usize,
    lengths: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    semantics: Semantics,
    scale: f32,
    targets: HashMap<AccessNodeId, SemanticId>,
    runs: HashMap<AccessNodeId, RunTarget>,
}

impl Snapshot {
    pub fn semantic_id(&self, id: AccessNodeId) -> Option<SemanticId> {
        self.targets.get(&id).copied()
    }

    pub fn action_request(
        &self,
        target: AccessNodeId,
        action: Action,
        data: Option<&ActionData>,
    ) -> Option<(SemanticId, SemanticAction)> {
        let semantic = self.semantic_id(target)?;
        let mapped = match action {
            Action::SetTextSelection => match data {
                Some(ActionData::SetTextSelection(selection)) => SemanticAction::SetTextSelection {
                    anchor: self.selection_offset(selection.anchor)?,
                    focus: self.selection_offset(selection.focus)?,
                },
                _ => return None,
            },
            _ => self::action(action, data)?,
        };
        Some((semantic, mapped))
    }

    fn selection_offset(&self, position: TextPosition) -> Option<usize> {
        let run = self.runs.get(&position.node)?;
        if position.character_index > run.lengths.len() {
            return None;
        }
        Some(run.grapheme_start + position.character_index)
    }
}

pub fn semantic_access_node_id(id: SemanticId) -> AccessNodeId {
    match id {
        SemanticId::Node(node) => AccessNodeId(node.as_u64() << 1),
        SemanticId::Rich { editor, key } => {
            AccessNodeId((1u64 << 63) | (rich_access_hash(editor.as_u64(), key) & HASH_MASK))
        }
    }
}

fn rich_access_hash(editor: u64, key: u64) -> u64 {
    let mut hash = mix_hash(editor ^ 0x517cc1b727220a95);
    hash ^= mix_hash(key.wrapping_add(0x9e3779b97f4a7c15));
    mix_hash(hash)
}

fn mix_hash(mut value: u64) -> u64 {
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
    value ^ (value >> 31)
}

pub fn text_run_node_id(id: NodeId, index: usize) -> AccessNodeId {
    AccessNodeId(TEXT_RUN_TAG | (rich_access_hash(id.as_u64(), index as u64) & HASH_MASK))
}

fn role(role: Role) -> AccessRole {
    match role {
        Role::Generic => AccessRole::GenericContainer,
        Role::Group => AccessRole::Group,
        Role::Application => AccessRole::Application,
        Role::Window => AccessRole::Window,
        Role::Dialog => AccessRole::Dialog,
        Role::AlertDialog => AccessRole::AlertDialog,
        Role::Alert => AccessRole::Alert,
        Role::Status => AccessRole::Status,
        Role::Tooltip => AccessRole::Tooltip,
        Role::Button => AccessRole::Button,
        Role::Label => AccessRole::Label,
        Role::Paragraph => AccessRole::Paragraph,
        Role::Heading => AccessRole::Heading,
        Role::Image => AccessRole::Image,
        Role::Link => AccessRole::Link,
        Role::TextInput => AccessRole::TextInput,
        Role::MultilineTextInput => AccessRole::MultilineTextInput,
        Role::SearchInput => AccessRole::SearchInput,
        Role::PasswordInput => AccessRole::PasswordInput,
        Role::List => AccessRole::List,
        Role::ListItem => AccessRole::ListItem,
        Role::Checkbox => AccessRole::CheckBox,
        Role::Radio => AccessRole::RadioButton,
        Role::RadioGroup => AccessRole::RadioGroup,
        Role::Switch => AccessRole::Switch,
        Role::Slider => AccessRole::Slider,
        Role::SpinButton => AccessRole::SpinButton,
        Role::Progress => AccessRole::ProgressIndicator,
        Role::Meter => AccessRole::Meter,
        Role::Menu => AccessRole::Menu,
        Role::MenuItem => AccessRole::MenuItem,
        Role::MenuBar => AccessRole::MenuBar,
        Role::Tab => AccessRole::Tab,
        Role::TabList => AccessRole::TabList,
        Role::TabPanel => AccessRole::TabPanel,
        Role::Toolbar => AccessRole::Toolbar,
        Role::Navigation => AccessRole::Navigation,
        Role::Form => AccessRole::Form,
        Role::ScrollView => AccessRole::ScrollView,
        Role::Table => AccessRole::Table,
        Role::Row => AccessRole::Row,
        Role::Cell => AccessRole::Cell,
        Role::ColumnHeader => AccessRole::ColumnHeader,
        Role::RowHeader => AccessRole::RowHeader,
        Role::Tree => AccessRole::Tree,
        Role::TreeItem => AccessRole::TreeItem,
        Role::ComboBox => AccessRole::ComboBox,
        Role::Select => AccessRole::ComboBox,
        Role::DateInput => AccessRole::DateInput,
        Role::TimeInput => AccessRole::TimeInput,
        Role::DateTimeInput => AccessRole::DateTimeInput,
        Role::ListBox => AccessRole::ListBox,
        Role::Option => AccessRole::ListBoxOption,
        Role::Log => AccessRole::Log,
        Role::Timer => AccessRole::Timer,
    }
}

fn scaled_rect(bounds: Rect, scale: f32) -> AccessRect {
    let scale = f64::from(scale);
    AccessRect {
        x0: f64::from(bounds.origin.x) * scale,
        y0: f64::from(bounds.origin.y) * scale,
        x1: f64::from(bounds.right()) * scale,
        y1: f64::from(bounds.bottom()) * scale,
    }
}

fn access_color(color: spes_color::Color) -> AccessColor {
    let [red, green, blue, alpha] = color.to_rgba8();
    AccessColor {
        red,
        green,
        blue,
        alpha,
    }
}

fn apply_inline_style(node: &mut Node, format: &TextFormat, background: Option<spes_color::Color>) {
    if let Some(family) = &format.family {
        node.set_font_family(family.clone());
    }
    node.set_font_size(format.size);
    node.set_font_weight(f32::from(format.weight));
    if matches!(format.style, FontStyle::Italic | FontStyle::Oblique) {
        node.set_italic();
    }
    node.set_text_align(match format.align {
        TextAlign::Left => AccessTextAlign::Left,
        TextAlign::Center => AccessTextAlign::Center,
        TextAlign::Right => AccessTextAlign::Right,
        TextAlign::Justify => AccessTextAlign::Justify,
    });
    if let Some(color) = format.color {
        node.set_foreground_color(access_color(color));
    }
    if let Some(color) = background {
        node.set_background_color(access_color(color));
    }
    let decoration_color = format
        .decoration_color
        .or(format.color)
        .map(access_color)
        .unwrap_or(AccessColor {
            red: 0,
            green: 0,
            blue: 0,
            alpha: 255,
        });
    match format.decoration.underline {
        UnderlineStyle::None => {}
        UnderlineStyle::Single => node.set_underline(AccessTextDecoration {
            style: TextDecorationStyle::Solid,
            color: decoration_color,
        }),
        UnderlineStyle::Double => node.set_underline(AccessTextDecoration {
            style: TextDecorationStyle::Double,
            color: decoration_color,
        }),
    }
    if format.decoration.strikethrough {
        node.set_strikethrough(AccessTextDecoration {
            style: TextDecorationStyle::Solid,
            color: decoration_color,
        });
    }
    if format.decoration.overline {
        node.set_overline(AccessTextDecoration {
            style: TextDecorationStyle::Solid,
            color: decoration_color,
        });
    }
}

fn cluster_index(target: usize, lengths: &[u8]) -> usize {
    let mut boundary = 0usize;
    for (index, length) in lengths.iter().enumerate() {
        if target == boundary {
            return index;
        }
        let next = boundary + usize::from(*length);
        assert!(
            target >= next,
            "a text selection offset lies on a grapheme cluster boundary"
        );
        boundary = next;
    }
    assert_eq!(
        target, boundary,
        "a text selection offset lies within the text run"
    );
    lengths.len()
}

fn selection_position(
    runs: &[SemanticsTextRun],
    run_ids: &[AccessNodeId],
    offset: usize,
) -> TextPosition {
    for (run, id) in runs.iter().zip(run_ids.iter()) {
        if offset < run.source.end {
            assert!(
                offset >= run.source.start,
                "a text selection offset lies inside a text run"
            );
            return TextPosition {
                node: *id,
                character_index: cluster_index(offset - run.source.start, &run.character_lengths),
            };
        }
    }
    let (run, id) = runs
        .last()
        .zip(run_ids.last())
        .expect("an editable semantic node carries text runs");
    assert_eq!(
        offset, run.source.end,
        "a text selection offset lies within the text"
    );
    TextPosition {
        node: *id,
        character_index: run.character_lengths.len(),
    }
}

fn build_node(node: &SemanticsNode, scale: f32) -> (Node, Vec<(AccessNodeId, Node)>) {
    let mut accessibility = Node::new(role(node.role));
    accessibility.set_bounds(scaled_rect(node.bounds, scale));
    if let Some(label) = &node.label {
        accessibility.set_label(label.clone());
    }
    if let Some(value) = &node.value {
        accessibility.set_value(value.clone());
    }
    if let Some(description) = &node.description {
        accessibility.set_description(description.clone());
    }
    if let Some(tooltip) = &node.tooltip {
        accessibility.set_tooltip(tooltip.clone());
    }
    if let Some(placeholder) = &node.placeholder {
        accessibility.set_placeholder(placeholder.clone());
    }
    if node.hidden {
        accessibility.set_hidden();
    }
    if node.modal {
        accessibility.set_modal();
    }
    if node.disabled {
        accessibility.set_disabled();
    }
    if node.invalid {
        accessibility.set_invalid(accesskit::Invalid::True);
    }
    if node.required {
        accessibility.set_required();
    }
    if node.read_only {
        accessibility.set_read_only();
    }
    if let Some(checked) = node.checked {
        accessibility.set_toggled(Toggled::from(checked));
    }
    if let Some(selected) = node.selected {
        accessibility.set_selected(selected);
    }
    if let Some(expanded) = node.expanded {
        accessibility.set_expanded(expanded);
    }
    if let Some(numeric) = node.numeric {
        accessibility.set_numeric_value(numeric.value);
        accessibility.set_min_numeric_value(numeric.min);
        accessibility.set_max_numeric_value(numeric.max);
        accessibility.set_numeric_value_step(numeric.step);
        accessibility.set_numeric_value_jump(numeric.jump);
    }
    if let Some(orientation) = node.orientation {
        accessibility.set_orientation(match orientation {
            Direction::Row => AccessOrientation::Horizontal,
            Direction::Column => AccessOrientation::Vertical,
        });
    }
    if node.multiselectable {
        accessibility.set_multiselectable();
    }
    if let Some(position) = node.position_in_set {
        accessibility.set_position_in_set(position as usize);
    }
    if let Some(size) = node.size_of_set {
        accessibility.set_size_of_set(size as usize);
    }
    if let Some(level) = node.level {
        accessibility.set_level(level as usize);
    }
    if let Some(row) = node.row_index {
        accessibility.set_row_index(row as usize);
    }
    if let Some(column) = node.column_index {
        accessibility.set_column_index(column as usize);
    }
    if let Some(rows) = node.row_count {
        accessibility.set_row_count(rows as usize);
    }
    if let Some(columns) = node.column_count {
        accessibility.set_column_count(columns as usize);
    }
    if let Some(direction) = node.sort_direction {
        accessibility.set_sort_direction(match direction {
            SortDirection::Ascending => AccessSortDirection::Ascending,
            SortDirection::Descending => AccessSortDirection::Descending,
            SortDirection::Other => AccessSortDirection::Other,
        });
    }
    if let Some(kind) = node.has_popup {
        accessibility.set_has_popup(match kind {
            PopupKind::Menu => HasPopup::Menu,
            PopupKind::Listbox => HasPopup::Listbox,
            PopupKind::Tree => HasPopup::Tree,
            PopupKind::Grid => HasPopup::Grid,
            PopupKind::Dialog => HasPopup::Dialog,
        });
    }
    if let Some(owner) = node.popup_for {
        accessibility.set_popup_for(semantic_access_node_id(owner));
    }
    if !node.labelled_by.is_empty() {
        accessibility.set_labelled_by(
            node.labelled_by
                .iter()
                .copied()
                .map(semantic_access_node_id)
                .collect::<Vec<AccessNodeId>>(),
        );
    }
    if !node.described_by.is_empty() {
        accessibility.set_described_by(
            node.described_by
                .iter()
                .copied()
                .map(semantic_access_node_id)
                .collect::<Vec<AccessNodeId>>(),
        );
    }
    if !node.controls.is_empty() {
        accessibility.set_controls(
            node.controls
                .iter()
                .copied()
                .map(semantic_access_node_id)
                .collect::<Vec<AccessNodeId>>(),
        );
    }
    if !node.owns.is_empty() {
        accessibility.set_owns(
            node.owns
                .iter()
                .copied()
                .map(semantic_access_node_id)
                .collect::<Vec<AccessNodeId>>(),
        );
    }
    if let Some(target) = node.active_descendant {
        accessibility.set_active_descendant(semantic_access_node_id(target));
    }
    if let Some(target) = node.error_message {
        accessibility.set_error_message(semantic_access_node_id(target));
    }
    if let Some(access_key) = &node.access_key {
        accessibility.set_access_key(access_key.clone());
    }
    if let Some(shortcut) = &node.keyboard_shortcut {
        accessibility.set_keyboard_shortcut(shortcut.clone());
    }
    match node.live {
        LiveRegion::Off => {}
        LiveRegion::Polite => {
            accessibility.set_live(Live::Polite);
            accessibility.set_live_atomic();
        }
        LiveRegion::Assertive => {
            accessibility.set_live(Live::Assertive);
            accessibility.set_live_atomic();
        }
    }
    let mut children: Vec<AccessNodeId> = node
        .children
        .iter()
        .copied()
        .map(semantic_access_node_id)
        .collect();
    let mut run_nodes: Vec<(AccessNodeId, Node)> = Vec::new();
    if node.editable {
        let document_id = node
            .id
            .node()
            .expect("an editable semantic node belongs to a document node");
        assert!(
            !node.text_runs.is_empty(),
            "an editable semantic node carries text runs"
        );
        let mut run_ids = Vec::with_capacity(node.text_runs.len());
        for (index, run_data) in node.text_runs.iter().enumerate() {
            let run_id = text_run_node_id(document_id, index);
            let mut run = Node::new(AccessRole::TextRun);
            run.set_bounds(scaled_rect(run_data.bounds, scale));
            run.set_value(run_data.value.clone());
            run.set_character_lengths(run_data.character_lengths.clone());
            run.set_character_positions(run_data.character_positions.clone());
            run.set_character_widths(run_data.character_widths.clone());
            run.set_word_starts(run_data.word_starts.clone());
            run.set_text_direction(if run_data.rtl {
                AccessTextDirection::RightToLeft
            } else {
                AccessTextDirection::LeftToRight
            });
            apply_inline_style(&mut run, &run_data.format, run_data.background);
            run_nodes.push((run_id, run));
            run_ids.push(run_id);
            children.push(run_id);
        }
        for index in 1..node.text_runs.len() {
            if node.text_runs[index - 1].line == node.text_runs[index].line {
                run_nodes[index - 1].1.set_next_on_line(run_ids[index]);
                run_nodes[index].1.set_previous_on_line(run_ids[index - 1]);
            }
        }
        if let Some(selection) = node.text_selection {
            accessibility.set_text_selection(TextSelection {
                anchor: selection_position(&node.text_runs, &run_ids, selection.anchor),
                focus: selection_position(&node.text_runs, &run_ids, selection.focus),
            });
        }
    }
    accessibility.set_children(children);
    if node.clickable {
        accessibility.add_action(Action::Click);
    }
    if node.focusable && !node.disabled {
        accessibility.add_action(Action::Focus);
    }
    if node.expanded.is_some() {
        match node.expanded {
            Some(true) => accessibility.add_action(Action::Collapse),
            Some(false) => accessibility.add_action(Action::Expand),
            None => {}
        }
    }
    if node.selectable && !node.disabled {
        accessibility.push_custom_action(CustomAction {
            id: CUSTOM_ACTION_TOGGLE_SELECTION,
            description: "Toggle selection".to_string(),
        });
    }
    if let Some(reorder) = node.reorder {
        for (available, id, description) in [
            (reorder.up, CUSTOM_ACTION_MOVE_UP, "Move up"),
            (reorder.down, CUSTOM_ACTION_MOVE_DOWN, "Move down"),
            (reorder.left, CUSTOM_ACTION_MOVE_LEFT, "Move left"),
            (reorder.right, CUSTOM_ACTION_MOVE_RIGHT, "Move right"),
        ] {
            if available {
                accessibility.push_custom_action(CustomAction {
                    id,
                    description: description.to_string(),
                });
            }
        }
    }
    if node.role.is_header() && !node.disabled {
        accessibility.push_custom_action(CustomAction {
            id: CUSTOM_ACTION_SORT,
            description: "Sort".to_string(),
        });
    }
    if node.rich {
        for (id, description) in [
            (CUSTOM_ACTION_NEXT_HEADING, "Next heading"),
            (CUSTOM_ACTION_PREVIOUS_HEADING, "Previous heading"),
            (CUSTOM_ACTION_NEXT_LIST, "Next list"),
            (CUSTOM_ACTION_PREVIOUS_LIST, "Previous list"),
            (CUSTOM_ACTION_NEXT_TABLE, "Next table"),
            (CUSTOM_ACTION_PREVIOUS_TABLE, "Previous table"),
            (CUSTOM_ACTION_NEXT_LINK, "Next link"),
            (CUSTOM_ACTION_PREVIOUS_LINK, "Previous link"),
        ] {
            accessibility.push_custom_action(CustomAction {
                id,
                description: description.to_string(),
            });
        }
    }
    if node.context_menu {
        accessibility.add_action(Action::ShowContextMenu);
    }
    if node.editable {
        accessibility.add_action(Action::SetTextSelection);
        if !node.disabled && !node.read_only {
            accessibility.push_custom_action(CustomAction {
                id: CUSTOM_ACTION_SELECT_ALL,
                description: "Select all".to_string(),
            });
        }
        if let Some(selection) = node.text_selection
            && selection.anchor != selection.focus
        {
            accessibility.push_custom_action(CustomAction {
                id: CUSTOM_ACTION_CLEAR_SELECTION,
                description: "Clear selection".to_string(),
            });
            if node.role != spes_document::Role::PasswordInput && !node.disabled && !node.read_only
            {
                accessibility.push_custom_action(CustomAction {
                    id: CUSTOM_ACTION_COPY_SELECTION,
                    description: "Copy selection".to_string(),
                });
                accessibility.push_custom_action(CustomAction {
                    id: CUSTOM_ACTION_CUT_SELECTION,
                    description: "Cut selection".to_string(),
                });
            }
        }
    }
    if node.editable && !node.disabled && !node.read_only {
        accessibility.add_action(Action::SetValue);
        accessibility.add_action(Action::ReplaceSelectedText);
    }
    if node.value_writable {
        accessibility.add_action(Action::Increment);
        accessibility.add_action(Action::Decrement);
        accessibility.add_action(Action::SetValue);
    }
    if node.date_writable {
        accessibility.add_action(Action::SetValue);
    }
    if node.time_writable {
        accessibility.add_action(Action::Increment);
        accessibility.add_action(Action::Decrement);
        accessibility.add_action(Action::SetValue);
    }
    if node.scrollable {
        accessibility.add_action(Action::ScrollUp);
        accessibility.add_action(Action::ScrollDown);
        accessibility.add_action(Action::ScrollLeft);
        accessibility.add_action(Action::ScrollRight);
        accessibility.add_action(Action::ScrollIntoView);
        accessibility.add_action(Action::SetScrollOffset);
        accessibility.set_scroll_x(node.scroll.x as f64);
        accessibility.set_scroll_y(node.scroll.y as f64);
        accessibility.set_scroll_x_min(0.0);
        accessibility.set_scroll_y_min(0.0);
        accessibility.set_scroll_x_max(node.scroll_limit.width as f64);
        accessibility.set_scroll_y_max(node.scroll_limit.height as f64);
    }
    (accessibility, run_nodes)
}

fn push_node(nodes: &mut Vec<(AccessNodeId, Node)>, node: &SemanticsNode, scale: f32) {
    let (accessibility, runs) = build_node(node, scale);
    nodes.push((semantic_access_node_id(node.id), accessibility));
    nodes.extend(runs);
}

pub fn update_tree(
    previous: Option<&Snapshot>,
    semantics: &Semantics,
    scale: f32,
    force_full: bool,
) -> (TreeUpdate, Snapshot) {
    let root = semantic_access_node_id(semantics.root);
    let current: HashMap<SemanticId, &SemanticsNode> =
        semantics.nodes.iter().map(|node| (node.id, node)).collect();
    let focus = semantics
        .focus
        .filter(|id| current.contains_key(id))
        .map_or(root, semantic_access_node_id);
    let full = force_full
        || previous.is_none()
        || previous.is_some_and(|snapshot| {
            snapshot.semantics.root != semantics.root || snapshot.scale != scale
        });
    let mut nodes = Vec::new();
    let mut tree = None;
    if full {
        for node in &semantics.nodes {
            push_node(&mut nodes, node, scale);
        }
        tree = Some(TreeInfo {
            root,
            toolkit_name: Some("Spes".to_string()),
            toolkit_version: Some(env!("CARGO_PKG_VERSION").to_string()),
        });
    } else if let Some(previous) = previous {
        let previous_nodes: HashMap<SemanticId, &SemanticsNode> = previous
            .semantics
            .nodes
            .iter()
            .map(|node| (node.id, node))
            .collect();
        for node in &semantics.nodes {
            if previous_nodes.get(&node.id).copied() != Some(node) {
                push_node(&mut nodes, node, scale);
            }
        }
    }
    let mut targets = HashMap::new();
    let mut runs = HashMap::new();
    for node in &semantics.nodes {
        targets.insert(semantic_access_node_id(node.id), node.id);
        if node.editable {
            let document_id = node
                .id
                .node()
                .expect("an editable semantic node belongs to a document node");
            let mut grapheme_start = 0usize;
            for (index, run) in node.text_runs.iter().enumerate() {
                let run_id = text_run_node_id(document_id, index);
                targets.insert(run_id, node.id);
                runs.insert(
                    run_id,
                    RunTarget {
                        grapheme_start,
                        lengths: run.character_lengths.clone(),
                    },
                );
                grapheme_start += run.character_lengths.len();
            }
        }
    }
    let update = TreeUpdate {
        nodes,
        tree,
        tree_id: TreeId::ROOT,
        focus,
    };
    let snapshot = Snapshot {
        semantics: semantics.clone(),
        scale,
        targets,
        runs,
    };
    (update, snapshot)
}

pub fn action(action: Action, data: Option<&ActionData>) -> Option<SemanticAction> {
    match action {
        Action::Click => Some(SemanticAction::Click),
        Action::Expand => Some(SemanticAction::Expand),
        Action::Collapse => Some(SemanticAction::Collapse),
        Action::ShowContextMenu => Some(SemanticAction::ShowContextMenu),
        Action::CustomAction => match data {
            Some(ActionData::CustomAction(CUSTOM_ACTION_TOGGLE_SELECTION)) => {
                Some(SemanticAction::ToggleSelected)
            }
            Some(ActionData::CustomAction(CUSTOM_ACTION_SORT)) => Some(SemanticAction::Sort),
            Some(ActionData::CustomAction(CUSTOM_ACTION_NEXT_HEADING)) => {
                Some(SemanticAction::RichNavigate(RichNavigation::NextHeading))
            }
            Some(ActionData::CustomAction(CUSTOM_ACTION_PREVIOUS_HEADING)) => Some(
                SemanticAction::RichNavigate(RichNavigation::PreviousHeading),
            ),
            Some(ActionData::CustomAction(CUSTOM_ACTION_NEXT_LIST)) => {
                Some(SemanticAction::RichNavigate(RichNavigation::NextList))
            }
            Some(ActionData::CustomAction(CUSTOM_ACTION_PREVIOUS_LIST)) => {
                Some(SemanticAction::RichNavigate(RichNavigation::PreviousList))
            }
            Some(ActionData::CustomAction(CUSTOM_ACTION_NEXT_TABLE)) => {
                Some(SemanticAction::RichNavigate(RichNavigation::NextTable))
            }
            Some(ActionData::CustomAction(CUSTOM_ACTION_PREVIOUS_TABLE)) => {
                Some(SemanticAction::RichNavigate(RichNavigation::PreviousTable))
            }
            Some(ActionData::CustomAction(CUSTOM_ACTION_NEXT_LINK)) => {
                Some(SemanticAction::RichNavigate(RichNavigation::NextLink))
            }
            Some(ActionData::CustomAction(CUSTOM_ACTION_PREVIOUS_LINK)) => {
                Some(SemanticAction::RichNavigate(RichNavigation::PreviousLink))
            }
            Some(ActionData::CustomAction(CUSTOM_ACTION_MOVE_UP)) => {
                Some(SemanticAction::Reorder(ReorderDirection::Up))
            }
            Some(ActionData::CustomAction(CUSTOM_ACTION_MOVE_DOWN)) => {
                Some(SemanticAction::Reorder(ReorderDirection::Down))
            }
            Some(ActionData::CustomAction(CUSTOM_ACTION_MOVE_LEFT)) => {
                Some(SemanticAction::Reorder(ReorderDirection::Left))
            }
            Some(ActionData::CustomAction(CUSTOM_ACTION_MOVE_RIGHT)) => {
                Some(SemanticAction::Reorder(ReorderDirection::Right))
            }
            Some(ActionData::CustomAction(CUSTOM_ACTION_SELECT_ALL)) => {
                Some(SemanticAction::SelectAll)
            }
            Some(ActionData::CustomAction(CUSTOM_ACTION_CLEAR_SELECTION)) => {
                Some(SemanticAction::ClearSelection)
            }
            Some(ActionData::CustomAction(CUSTOM_ACTION_COPY_SELECTION)) => {
                Some(SemanticAction::CopySelection)
            }
            Some(ActionData::CustomAction(CUSTOM_ACTION_CUT_SELECTION)) => {
                Some(SemanticAction::CutSelection)
            }
            _ => None,
        },
        Action::Focus => Some(SemanticAction::Focus),
        Action::Blur => Some(SemanticAction::Blur),
        Action::ScrollUp => Some(SemanticAction::ScrollUp),
        Action::ScrollDown => Some(SemanticAction::ScrollDown),
        Action::ScrollLeft => Some(SemanticAction::ScrollLeft),
        Action::ScrollRight => Some(SemanticAction::ScrollRight),
        Action::ScrollIntoView => Some(SemanticAction::ScrollIntoView),
        Action::SetScrollOffset => match data {
            Some(ActionData::SetScrollOffset(point)) => Some(SemanticAction::SetScrollOffset(
                Point::new(point.x as f32, point.y as f32),
            )),
            _ => None,
        },
        Action::SetValue => match data {
            Some(ActionData::Value(text)) => Some(SemanticAction::SetValue(text.to_string())),
            Some(ActionData::NumericValue(value)) => Some(SemanticAction::SetNumericValue(*value)),
            _ => None,
        },
        Action::Increment => Some(SemanticAction::Increment),
        Action::Decrement => Some(SemanticAction::Decrement),
        Action::ReplaceSelectedText => match data {
            Some(ActionData::Value(text)) => {
                Some(SemanticAction::ReplaceSelectedText(text.to_string()))
            }
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use accesskit_consumer::Tree;
    use spes_geometry::Size;
    use spes_ui::Ui;
    use unicode_segmentation::UnicodeSegmentation;

    fn grapheme_index(text: &str, byte: usize) -> usize {
        text[..byte].graphemes(true).count()
    }

    fn text_runs(update: &TreeUpdate, editor: NodeId, count: usize) -> Vec<&Node> {
        (0..count)
            .map(|index| {
                &update
                    .nodes
                    .iter()
                    .find(|(id, _)| *id == text_run_node_id(editor, index))
                    .unwrap_or_else(|| panic!("text run {index} exists"))
                    .1
            })
            .collect()
    }

    fn check_text_run_nodes(update: &TreeUpdate, semantics: &Semantics, editor: NodeId) {
        let editor_node = semantics
            .nodes
            .iter()
            .find(|node| node.id == editor)
            .expect("the editor semantic node exists");
        let runs = &editor_node.text_runs;
        assert!(!runs.is_empty());
        let joined: String = runs.iter().map(|run| run.value.as_str()).collect();
        assert_eq!(joined, editor_node.value.as_deref().unwrap_or_default());
        let mut cursor = 0usize;
        for run in runs {
            assert_eq!(run.source.start, cursor);
            cursor = run.source.end;
            assert_eq!(
                run.character_lengths
                    .iter()
                    .map(|length| usize::from(*length))
                    .sum::<usize>(),
                run.value.len()
            );
            assert_eq!(run.character_lengths.len(), run.character_positions.len());
            assert_eq!(run.character_lengths.len(), run.character_widths.len());
            assert!(run.character_lengths.len() <= 255);
            assert!(run.word_starts.windows(2).all(|pair| pair[0] < pair[1]));
            assert!(
                run.word_starts
                    .iter()
                    .all(|start| usize::from(*start) < run.character_lengths.len())
            );
            assert!(run.bounds.size.height > 0.0);
        }
        assert_eq!(
            cursor,
            editor_node.value.as_deref().unwrap_or_default().len()
        );
        let nodes = text_runs(update, editor, runs.len());
        for (index, node) in nodes.iter().enumerate() {
            assert_eq!(node.role(), AccessRole::TextRun);
            assert_eq!(node.value(), Some(runs[index].value.as_str()));
            assert_eq!(
                node.character_lengths(),
                runs[index].character_lengths.as_slice()
            );
            assert_eq!(
                node.character_positions(),
                Some(runs[index].character_positions.as_slice())
            );
            assert_eq!(
                node.character_widths(),
                Some(runs[index].character_widths.as_slice())
            );
            assert_eq!(node.word_starts(), runs[index].word_starts.as_slice());
            if index > 0 && runs[index - 1].line == runs[index].line {
                assert_eq!(
                    node.previous_on_line(),
                    Some(text_run_node_id(editor, index - 1))
                );
                assert_eq!(
                    nodes[index - 1].next_on_line(),
                    Some(text_run_node_id(editor, index))
                );
            } else {
                assert_eq!(node.previous_on_line(), None);
            }
            if index + 1 < runs.len() && runs[index + 1].line == runs[index].line {
                assert_eq!(
                    node.next_on_line(),
                    Some(text_run_node_id(editor, index + 1))
                );
            } else {
                assert_eq!(node.next_on_line(), None);
            }
        }
    }

    fn consumer_node(tree: &Tree, id: SemanticId) -> accesskit_consumer::NodeRef<'_> {
        tree.state()
            .node_by_tree_local_id(semantic_access_node_id(id), TreeId::ROOT)
            .expect("the semantic node is part of the accessibility tree")
    }

    fn full_update(ui: &Ui) -> (TreeUpdate, Snapshot) {
        update_tree(None, &ui.semantics(), ui.scale(), true)
    }

    fn find(update: &TreeUpdate, id: impl Into<SemanticId>) -> &Node {
        let id = semantic_access_node_id(id.into());
        &update
            .nodes
            .iter()
            .find(|(node_id, _)| *node_id == id)
            .unwrap()
            .1
    }

    fn menu_panel_item(ui: &Ui, label: &str) -> SemanticsNode {
        let semantics = ui.semantics();
        let by_id: HashMap<SemanticId, &SemanticsNode> =
            semantics.nodes.iter().map(|node| (node.id, node)).collect();
        semantics
            .nodes
            .iter()
            .find(|node| {
                if node.role != Role::MenuItem || node.label.as_deref() != Some(label) {
                    return false;
                }
                let mut parent = node.parent;
                while let Some(id) = parent {
                    let Some(ancestor) = by_id.get(&id) else {
                        return false;
                    };
                    if ancestor.role == Role::Menu {
                        return true;
                    }
                    parent = ancestor.parent;
                }
                false
            })
            .cloned()
            .unwrap_or_else(|| panic!("the menu panel row {label:?} exists"))
    }

    #[test]
    fn accessible_node_ids_stay_distinct_across_editors_and_runs() {
        let mut ids = std::collections::HashSet::new();
        for editor in 1..=64u64 {
            for index in 0..=32usize {
                assert!(
                    ids.insert(text_run_node_id(NodeId::from_u64(editor), index)),
                    "text run ids are unique"
                );
            }
            for key in 1..=32u64 {
                assert!(
                    ids.insert(semantic_access_node_id(SemanticId::Rich {
                        editor: NodeId::from_u64(editor),
                        key,
                    })),
                    "rich node ids are unique"
                );
            }
        }
    }

    #[test]
    fn builds_accessibility_tree() {
        let ui = Ui::from_toml(
            r##"
            [ui]
            name = "root"
            width = 200
            height = 100

            [[ui.children]]
            name = "button"
            role = "button"
            label = "Save"
            pointer = true
            focusable = true
            width = 80
            height = 30
            "##,
            Size::new(200.0, 100.0),
        );
        let semantics = ui.semantics();
        let (update, _) = full_update(&ui);
        let tree = update.tree.as_ref().unwrap();
        assert_eq!(
            tree.root,
            semantic_access_node_id(SemanticId::Node(ui.document().root()))
        );
        let button = semantics
            .nodes
            .iter()
            .find(|node| node.label.as_deref() == Some("Save"))
            .unwrap();
        let accessibility = find(&update, button.id);
        assert_eq!(accessibility.role(), AccessRole::Button);
        assert!(accessibility.supports_action(Action::Click));
        assert!(accessibility.supports_action(Action::Focus));
        assert_eq!(
            accessibility.bounds(),
            Some(AccessRect {
                x0: 0.0,
                y0: 0.0,
                x1: 80.0,
                y1: 30.0,
            })
        );
    }

    #[test]
    fn sends_incremental_updates_and_live_regions() {
        let mut ui = Ui::from_toml(
            r##"
            [data]
            message = "Ready"
            show = true

            [ui]
            width = 200
            height = 100

            [[ui.children]]
            name = "status"
            role = "status"
            live = "polite"
            text = "{message}"
            width = 120
            height = 24

            [[ui.children]]
            name = "extra"
            label = "Extra"
            visible = "{show}"
            width = 60
            height = 20
            "##,
            Size::new(200.0, 100.0),
        );
        let (initial, _) = full_update(&ui);
        assert!(initial.tree.is_some());
        let status = ui.document().find("status").unwrap();
        let status_node = find(&initial, status);
        assert_eq!(status_node.live(), Some(Live::Polite));
        assert_eq!(status_node.label(), Some("Ready"));
        let (_, snapshot) = update_tree(None, &ui.semantics(), ui.scale(), true);
        ui.store_mut().set(
            &spes_data::Path::parse("message"),
            spes_data::Value::Text("Done".into()),
        );
        ui.update();
        let semantics = ui.semantics();
        let (update, snapshot) = update_tree(Some(&snapshot), &semantics, ui.scale(), false);
        assert!(update.tree.is_none());
        assert_eq!(update.nodes.len(), 1);
        assert_eq!(
            update.nodes[0].0,
            semantic_access_node_id(SemanticId::Node(status))
        );
        assert_eq!(update.nodes[0].1.label(), Some("Done"));
        assert_eq!(update.nodes[0].1.live(), Some(Live::Polite));
        ui.store_mut().set(
            &spes_data::Path::parse("show"),
            spes_data::Value::Bool(false),
        );
        ui.update();
        let semantics = ui.semantics();
        let (update, _) = update_tree(Some(&snapshot), &semantics, ui.scale(), false);
        let root = ui.document().root();
        assert!(
            update
                .nodes
                .iter()
                .any(|(id, _)| *id == semantic_access_node_id(SemanticId::Node(root)))
        );
        assert!(!update.nodes.iter().any(|(id, _)| *id
            == semantic_access_node_id(SemanticId::Node(ui.document().find("extra").unwrap(),))));
    }

    #[test]
    fn exposes_text_selection_and_value_actions() {
        let mut ui = Ui::from_toml(
            r##"
            [data]
            name = "Hello"

            [ui]
            width = 240
            height = 80

            [[ui.children]]
            name = "field"
            role = "text_input"
            text = "{name}"
            label = "Name"
            description = "Your name"
            placeholder = "Type here"
            required = true
            width = 160
            height = 30
            pointer = true
            focusable = true
            "##,
            Size::new(240.0, 80.0),
        );
        let field = ui.document().find("field").unwrap();
        ui.set_focus(Some(field));
        assert!(ui.select_all());
        let semantics = ui.semantics();
        let field_node = semantics
            .nodes
            .iter()
            .find(|node| node.id == field)
            .unwrap();
        assert_eq!(field_node.value.as_deref(), Some("Hello"));
        assert_eq!(
            field_node.text_selection,
            Some(spes_ui::SemanticsTextSelection {
                anchor: 0,
                focus: 5
            })
        );
        let (update, _) = full_update(&ui);
        let accessibility = find(&update, field);
        assert_eq!(accessibility.role(), AccessRole::TextInput);
        assert_eq!(accessibility.description(), Some("Your name"));
        assert_eq!(accessibility.placeholder(), Some("Type here"));
        assert!(accessibility.is_required());
        assert!(accessibility.supports_action(Action::SetValue));
        assert!(accessibility.supports_action(Action::SetTextSelection));
        assert!(accessibility.supports_action(Action::ReplaceSelectedText));
        for id in [
            CUSTOM_ACTION_SELECT_ALL,
            CUSTOM_ACTION_CLEAR_SELECTION,
            CUSTOM_ACTION_COPY_SELECTION,
            CUSTOM_ACTION_CUT_SELECTION,
        ] {
            assert!(
                accessibility
                    .custom_actions()
                    .iter()
                    .any(|custom| custom.id == id),
                "the editable exposes selection custom action {id}"
            );
        }
        assert_eq!(
            action(
                Action::CustomAction,
                Some(&ActionData::CustomAction(CUSTOM_ACTION_SELECT_ALL))
            ),
            Some(SemanticAction::SelectAll)
        );
        assert_eq!(
            action(
                Action::CustomAction,
                Some(&ActionData::CustomAction(CUSTOM_ACTION_CLEAR_SELECTION))
            ),
            Some(SemanticAction::ClearSelection)
        );
        assert_eq!(
            action(
                Action::CustomAction,
                Some(&ActionData::CustomAction(CUSTOM_ACTION_COPY_SELECTION))
            ),
            Some(SemanticAction::CopySelection)
        );
        assert_eq!(
            action(
                Action::CustomAction,
                Some(&ActionData::CustomAction(CUSTOM_ACTION_CUT_SELECTION))
            ),
            Some(SemanticAction::CutSelection)
        );
        let selection = accessibility.text_selection().unwrap();
        assert_eq!(selection.anchor.node, text_run_node_id(field, 0));
        assert_eq!(selection.anchor.character_index, 0);
        assert_eq!(selection.focus.character_index, 5);
        let run = &update
            .nodes
            .iter()
            .find(|(id, _)| *id == text_run_node_id(field, 0))
            .unwrap()
            .1;
        assert_eq!(run.role(), AccessRole::TextRun);
        assert_eq!(run.value(), Some("Hello"));
        assert_eq!(run.character_lengths(), &[1, 1, 1, 1, 1]);
        assert_eq!(run.character_positions().unwrap().len(), 5);
        assert_eq!(run.character_widths().unwrap().len(), 5);
        assert_eq!(run.word_starts(), &[0]);
        let replace = action(
            Action::ReplaceSelectedText,
            Some(&ActionData::Value("Hi".into())),
        );
        assert_eq!(
            replace,
            Some(SemanticAction::ReplaceSelectedText("Hi".to_string()))
        );
        let (_, snapshot) = full_update(&ui);
        let selection_action = snapshot.action_request(
            semantic_access_node_id(field.into()),
            Action::SetTextSelection,
            Some(&ActionData::SetTextSelection(TextSelection {
                anchor: TextPosition {
                    node: text_run_node_id(field, 0),
                    character_index: 1,
                },
                focus: TextPosition {
                    node: text_run_node_id(field, 0),
                    character_index: 3,
                },
            })),
        );
        assert_eq!(
            selection_action,
            Some((
                field.into(),
                SemanticAction::SetTextSelection {
                    anchor: 1,
                    focus: 3
                }
            ))
        );
        assert_eq!(
            ui.semantic_action(
                field,
                SemanticAction::SetTextSelection {
                    anchor: 1,
                    focus: 3
                }
            ),
            None
        );
        let semantics = ui.semantics();
        let selection = semantics
            .nodes
            .iter()
            .find(|node| node.id == field)
            .unwrap()
            .text_selection
            .unwrap();
        assert_eq!(
            selection,
            spes_ui::SemanticsTextSelection {
                anchor: 1,
                focus: 3
            }
        );
        assert_eq!(
            ui.semantic_action(field, SemanticAction::ReplaceSelectedText("i".into())),
            Some(spes_ui::UiEvent::TextChanged {
                node: field,
                text: "Hilo".to_string()
            })
        );
    }

    #[test]
    fn exposes_rich_text_structure_selection_and_navigation() {
        let mut ui = Ui::from_toml(
            r##"
            [data.note]
            blocks = [
                { kind = "heading", level = 1, runs = [{ text = "Title" }] },
                { kind = "paragraph", runs = [
                    { text = "See " },
                    { text = "site", link = "https://spes.dev" },
                ] },
                { kind = "list", ordered = true, items = [
                    { blocks = [{ kind = "paragraph", runs = [{ text = "one" }] }] },
                    { blocks = [{ kind = "paragraph", runs = [{ text = "two" }] }] },
                ] },
                { kind = "table", rows = [
                    { cells = [
                        { header = true, blocks = [{ kind = "paragraph", runs = [{ text = "A" }] }] },
                        { header = true, blocks = [{ kind = "paragraph", runs = [{ text = "B" }] }] },
                    ] },
                    { cells = [
                        { blocks = [{ kind = "paragraph", runs = [{ text = "C" }] }] },
                        { blocks = [{ kind = "paragraph", runs = [{ text = "D" }] }] },
                    ] },
                ] },
            ]

            [ui]
            width = 360
            height = 320

            [[ui.children]]
            name = "editor"
            role = "multiline_text_input"
            text = "{note}"
            width = 340
            height = 300
            "##,
            Size::new(360.0, 320.0),
        );
        let editor = ui.document().find("editor").unwrap();
        ui.set_focus(Some(editor));
        let (update, snapshot) = full_update(&ui);
        let semantics = ui.semantics();
        let heading = semantics
            .nodes
            .iter()
            .find(|node| node.role == Role::Heading)
            .expect("heading semantics exist");
        let heading_access = find(&update, heading.id);
        assert_eq!(heading_access.role(), AccessRole::Heading);
        assert_eq!(heading_access.label(), Some("Title"));
        assert_eq!(heading_access.level(), Some(1));
        assert!(heading_access.supports_action(Action::Focus));
        let link = semantics
            .nodes
            .iter()
            .find(|node| node.role == Role::Link)
            .expect("link semantics exist");
        let link_access = find(&update, link.id);
        assert_eq!(link_access.role(), AccessRole::Link);
        assert_eq!(link_access.label(), Some("site"));
        assert_eq!(link_access.description(), Some("https://spes.dev"));
        assert!(link_access.supports_action(Action::Click));
        assert!(link_access.supports_action(Action::Focus));
        let table = semantics
            .nodes
            .iter()
            .find(|node| node.role == Role::Table)
            .expect("table semantics exist");
        let table_access = find(&update, table.id);
        assert_eq!(table_access.role(), AccessRole::Table);
        assert_eq!(table_access.row_count(), Some(2));
        assert_eq!(table_access.column_count(), Some(2));
        let header_cell = semantics
            .nodes
            .iter()
            .find(|node| node.role == Role::ColumnHeader)
            .expect("column header semantics exist");
        let header_access = find(&update, header_cell.id);
        assert_eq!(header_access.role(), AccessRole::ColumnHeader);
        assert_eq!(header_access.row_index(), Some(0));
        assert_eq!(header_access.column_index(), Some(0));
        assert_eq!(
            snapshot.semantic_id(semantic_access_node_id(heading.id)),
            Some(heading.id)
        );
        assert_eq!(
            snapshot.semantic_id(semantic_access_node_id(link.id)),
            Some(link.id)
        );
        let canonical = "Title\nSee site\none\ntwo\nA\nB\nC\nD";
        let editor_node = semantics
            .nodes
            .iter()
            .find(|node| node.id == editor)
            .expect("editor semantics exist");
        assert_eq!(editor_node.value.as_deref(), Some(canonical));
        let runs: Vec<&Node> = editor_node
            .text_runs
            .iter()
            .enumerate()
            .map(|(index, _)| {
                &update
                    .nodes
                    .iter()
                    .find(|(id, _)| *id == text_run_node_id(editor, index))
                    .expect("rich editor text run exists")
                    .1
            })
            .collect();
        let joined: String = runs
            .iter()
            .map(|run| run.value().unwrap_or_default())
            .collect();
        assert_eq!(joined, canonical);
        assert!(runs.len() >= canonical.lines().count());
        assert_eq!(
            ui.semantic_action_id(heading.id, SemanticAction::Focus),
            Some(spes_ui::UiEvent::FocusChanged(Some(editor)))
        );
        assert_eq!(
            ui.semantic_action_id(link.id, SemanticAction::Click),
            Some(spes_ui::UiEvent::LinkActivated {
                node: editor,
                target: "https://spes.dev".to_string(),
            })
        );
        assert_eq!(
            action(Action::CustomAction, Some(&ActionData::CustomAction(3))),
            Some(SemanticAction::RichNavigate(
                spes_ui::RichNavigation::NextHeading
            ))
        );
        let start = canonical.find("one").unwrap();
        let end = start + "one\ntwo".len();
        ui.semantic_action(
            editor,
            SemanticAction::SetTextSelection {
                anchor: start,
                focus: end,
            },
        );
        assert_eq!(ui.copy_selection().as_deref(), Some("one\ntwo"));
        ui.semantic_action(
            editor,
            SemanticAction::RichNavigate(spes_ui::RichNavigation::NextTable),
        );
        let next = ui.semantics();
        let editor_node = next.nodes.iter().find(|node| node.id == editor).unwrap();
        let table_start = canonical.find('A').unwrap();
        assert_eq!(
            editor_node.text_selection,
            Some(spes_ui::SemanticsTextSelection {
                anchor: table_start,
                focus: table_start,
            })
        );
    }

    #[test]
    fn password_input_masks_accessibility_value_runs_and_selection() {
        let mut ui = Ui::from_toml(
            r##"
            [data]
            secret = "Ada"

            [ui]
            width = 200
            height = 80

            [[ui.children]]
            name = "password"
            role = "password_input"
            text = "{secret}"
            width = 160
            height = 30
            position = "absolute"
            left = 10
            top = 10
            pointer = true
            focusable = true
            "##,
            Size::new(200.0, 80.0),
        );
        let field = ui.document().find("password").unwrap();
        ui.set_focus(Some(field));
        let semantics = ui.semantics();
        let editor = semantics
            .nodes
            .iter()
            .find(|node| node.id == field)
            .unwrap();
        assert_eq!(editor.value.as_deref(), Some("•••"));
        assert!(editor.text_runs.iter().all(|run| {
            run.character_lengths.iter().all(|length| *length == 3)
                && run.value.chars().all(|character| character == '•')
        }));
        let (update, snapshot) = full_update(&ui);
        let node = find(&update, field);
        assert_eq!(node.role(), AccessRole::PasswordInput);
        assert_eq!(node.value(), Some("•••"));
        assert!(node.supports_action(Action::SetValue));
        assert!(node.supports_action(Action::ReplaceSelectedText));
        assert!(node.supports_action(Action::SetTextSelection));
        check_text_run_nodes(&update, &semantics, field);
        let run = text_run_node_id(field, 0);
        let selection = TextSelection {
            anchor: TextPosition {
                node: run,
                character_index: 0,
            },
            focus: TextPosition {
                node: run,
                character_index: 2,
            },
        };
        let (id, action) = snapshot
            .action_request(
                run,
                Action::SetTextSelection,
                Some(&ActionData::SetTextSelection(selection)),
            )
            .unwrap();
        assert_eq!(id, field);
        assert_eq!(
            action,
            SemanticAction::SetTextSelection {
                anchor: 0,
                focus: 2
            }
        );
        assert_eq!(ui.semantic_action_id(id, action), None);
        let semantics = ui.semantics();
        let editor = semantics
            .nodes
            .iter()
            .find(|node| node.id == field)
            .unwrap();
        assert_eq!(
            editor.text_selection,
            Some(spes_ui::SemanticsTextSelection {
                anchor: 0,
                focus: 6
            })
        );
        assert_eq!(
            ui.semantic_action(field, SemanticAction::ReplaceSelectedText("Z".into())),
            Some(spes_ui::UiEvent::TextChanged {
                node: field,
                text: "Za".into()
            })
        );
        assert_eq!(ui.copy_selection(), None);
    }

    #[test]
    fn menu_accessibility_exposes_popup_relations_shortcuts_and_actions() {
        let mut ui = Ui::from_toml(
            r##"
            app_menu = "main"

            [data]
            saved = false

            [actions]
            save = { set = { path = "saved", value = true } }

            [menus.main]
            items = [
              { label = "File", items = [
                { label = "More", items = [
                  { label = "&Save", action = "save", shortcut = "Ctrl+S" },
                ] },
              ] },
            ]

            [ui]
            width = 280
            height = 180

            [[ui.children]]
            name = "area"
            pointer = true
            position = "absolute"
            left = 10
            top = 60
            width = 120
            height = 60
            context_menu = "main"
            "##,
            Size::new(280.0, 180.0),
        );
        ui.set_client_menu_bar(true);
        assert!(ui.open_menu_bar());
        let more = menu_panel_item(&ui, "More");
        assert_eq!(
            ui.semantic_action(more.id, SemanticAction::Expand),
            Some(spes_ui::UiEvent::Click(
                more.id.node().expect("a menu node is a document node")
            ))
        );
        let save = menu_panel_item(&ui, "Save");
        let file_bar = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.role == Role::MenuItem && node.label.as_deref() == Some("File"))
            .expect("the File bar entry exists");
        let menu_panel = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.role == Role::Menu && node.popup_for == Some(more.id))
            .expect("the submenu popup exists");
        let (update, _) = full_update(&ui);
        let file_access = find(&update, file_bar.id);
        assert_eq!(file_access.has_popup(), Some(HasPopup::Menu));
        assert_eq!(file_access.is_expanded(), Some(true));
        assert!(file_access.supports_action(Action::Collapse));
        let menu_access = find(&update, menu_panel.id);
        assert_eq!(
            menu_access.popup_for(),
            Some(semantic_access_node_id(more.id))
        );
        let save_access = find(&update, save.id);
        assert_eq!(save_access.access_key(), Some("S"));
        assert_eq!(save_access.keyboard_shortcut(), Some("ctrl+s"));
        assert!(save_access.supports_action(Action::Click));
        assert_eq!(action(Action::Expand, None), Some(SemanticAction::Expand));
        assert_eq!(
            action(Action::Collapse, None),
            Some(SemanticAction::Collapse)
        );
        assert_eq!(
            action(Action::ShowContextMenu, None),
            Some(SemanticAction::ShowContextMenu)
        );
        assert_eq!(
            ui.semantic_action(save.id, SemanticAction::Click),
            Some(spes_ui::UiEvent::Click(
                save.id.node().expect("a menu node is a document node")
            ))
        );
        assert!(
            ui.store()
                .expect(&spes_data::Path::parse("saved"))
                .as_bool()
        );
        let area = ui.document().find("area").unwrap();
        ui.semantic_action(area, SemanticAction::ShowContextMenu);
        assert!(ui.menu_open());
        let (update, _) = full_update(&ui);
        let context_menu = ui
            .semantics()
            .nodes
            .into_iter()
            .find(|node| node.role == Role::Menu && node.popup_for == Some(area.into()))
            .expect("the context menu popup exists");
        assert_eq!(
            find(&update, context_menu.id).popup_for(),
            Some(semantic_access_node_id(SemanticId::Node(area)))
        );
    }

    #[test]
    fn maps_roles_states_and_actions() {
        let ui = Ui::from_toml(
            r##"
            [data]
            agree = true
            open = false

            [ui]
            width = 200
            height = 100

            [[ui.children]]
            name = "check"
            role = "checkbox"
            label = "Agree"
            checked = "{agree}"
            width = 20
            height = 20

            [[ui.children]]
            name = "expander"
            role = "menu_item"
            label = "More"
            expanded = "{open}"
            width = 40
            height = 20

            [[ui.children]]
            name = "slider"
            role = "slider"
            text = "42"
            width = 80
            height = 20
            "##,
            Size::new(200.0, 100.0),
        );
        let check = ui.document().find("check").unwrap();
        let expander = ui.document().find("expander").unwrap();
        let slider = ui.document().find("slider").unwrap();
        let (update, _) = full_update(&ui);
        let check_node = find(&update, check);
        assert_eq!(check_node.role(), AccessRole::CheckBox);
        assert_eq!(check_node.toggled(), Some(Toggled::True));
        let expander_node = find(&update, expander);
        assert_eq!(expander_node.role(), AccessRole::MenuItem);
        assert_eq!(expander_node.is_expanded(), Some(false));
        let slider_node = find(&update, slider);
        assert_eq!(slider_node.role(), AccessRole::Slider);
        assert_eq!(slider_node.value(), Some("42"));
        assert_eq!(action(Action::Click, None), Some(SemanticAction::Click));
        assert_eq!(
            action(Action::ScrollDown, None),
            Some(SemanticAction::ScrollDown)
        );
        assert_eq!(
            action(Action::SetValue, Some(&ActionData::Value("text".into()))),
            Some(SemanticAction::SetValue("text".to_string()))
        );
        let key = crate::input::key(&winit::keyboard::Key::Named(winit::keyboard::NamedKey::Tab));
        assert_eq!(key, spes_ui::Key::Named(spes_ui::NamedKey::Tab));
    }

    #[test]
    fn maps_structural_collections_selection_sort_and_custom_actions() {
        let mut ui = Ui::from_toml(
            r##"
            [data]
            sel_a = false
            sel_b = false
            tree_open = true
            sort_col = "ascending"
            sorted = false

            [actions]
            fire = { set = { path = "sorted", value = true } }

            [ui]
            width = 360
            height = 320

            [[ui.children]]
            name = "list"
            role = "list"
            multiselectable = true
            width = 180
            height = 60

            [[ui.children.children]]
            name = "item_a"
            role = "list_item"
            label = "A"
            selected = "{sel_a}"
            focusable = true
            width = 80
            height = 24

            [[ui.children.children]]
            name = "item_b"
            role = "list_item"
            label = "B"
            selected = "{sel_b}"
            focusable = true
            width = 80
            height = 24

            [[ui.children]]
            name = "tree"
            role = "tree"
            width = 180
            height = 80

            [[ui.children.children]]
            name = "tree_root"
            role = "tree_item"
            label = "Root"
            expanded = "{tree_open}"
            focusable = true
            width = 120
            height = 24

            [[ui.children.children.children]]
            name = "tree_child"
            role = "tree_item"
            label = "Child"
            focusable = true
            width = 100
            height = 24

            [[ui.children]]
            name = "table"
            role = "table"
            width = 320
            height = 80

            [[ui.children.children]]
            name = "row"
            role = "row"
            width = 320
            height = 24

            [[ui.children.children.children]]
            name = "name_header"
            role = "column_header"
            label = "Name"
            sort = "{sort_col}"
            on_click = "fire"
            focusable = true
            width = 160
            height = 24

            [[ui.children.children.children]]
            name = "name_cell"
            role = "cell"
            label = "Alice"
            focusable = true
            width = 160
            height = 24
            "##,
            Size::new(360.0, 320.0),
        );
        let list = ui.document().find("list").unwrap();
        let item_b = ui.document().find("item_b").unwrap();
        let tree_root = ui.document().find("tree_root").unwrap();
        let tree_child = ui.document().find("tree_child").unwrap();
        let table = ui.document().find("table").unwrap();
        let name_header = ui.document().find("name_header").unwrap();
        let name_cell = ui.document().find("name_cell").unwrap();
        let (update, _) = full_update(&ui);
        let list_node = find(&update, list);
        assert_eq!(list_node.role(), AccessRole::List);
        assert!(list_node.is_multiselectable());
        assert_eq!(list_node.size_of_set(), Some(2));
        let item_node = find(&update, item_b);
        assert_eq!(item_node.role(), AccessRole::ListItem);
        assert_eq!(item_node.position_in_set(), Some(1));
        assert_eq!(item_node.is_selected(), Some(false));
        assert!(item_node.supports_action(Action::Click));
        assert!(
            item_node
                .custom_actions()
                .iter()
                .any(|custom| custom.id == CUSTOM_ACTION_TOGGLE_SELECTION)
        );
        let root_node = find(&update, tree_root);
        assert_eq!(root_node.role(), AccessRole::TreeItem);
        assert_eq!(root_node.level(), Some(0));
        assert_eq!(root_node.size_of_set(), Some(1));
        assert_eq!(root_node.is_expanded(), Some(true));
        assert!(root_node.supports_action(Action::Collapse));
        let child_node = find(&update, tree_child);
        assert_eq!(child_node.level(), Some(1));
        assert_eq!(child_node.position_in_set(), Some(0));
        let table_node = find(&update, table);
        assert_eq!(table_node.role(), AccessRole::Table);
        assert_eq!(table_node.row_count(), Some(1));
        assert_eq!(table_node.column_count(), Some(2));
        let header_node = find(&update, name_header);
        assert_eq!(header_node.role(), AccessRole::ColumnHeader);
        assert_eq!(header_node.row_index(), Some(0));
        assert_eq!(header_node.column_index(), Some(0));
        assert_eq!(
            header_node.sort_direction(),
            Some(AccessSortDirection::Ascending)
        );
        assert_eq!(
            header_node.sort_direction(),
            Some(AccessSortDirection::Ascending)
        );
        assert!(
            header_node
                .custom_actions()
                .iter()
                .any(|custom| custom.id == CUSTOM_ACTION_SORT)
        );
        let cell_node = find(&update, name_cell);
        assert_eq!(cell_node.role(), AccessRole::Cell);
        assert_eq!(cell_node.row_index(), Some(0));
        assert_eq!(cell_node.column_index(), Some(1));
        assert_eq!(
            action(
                Action::CustomAction,
                Some(&ActionData::CustomAction(CUSTOM_ACTION_TOGGLE_SELECTION))
            ),
            Some(SemanticAction::ToggleSelected)
        );
        assert_eq!(
            action(
                Action::CustomAction,
                Some(&ActionData::CustomAction(CUSTOM_ACTION_SORT))
            ),
            Some(SemanticAction::Sort)
        );
        assert_eq!(
            ui.semantic_action(item_b, SemanticAction::ToggleSelected),
            Some(spes_ui::UiEvent::SelectionChanged {
                node: item_b,
                selected: true
            })
        );
        assert!(
            ui.store()
                .expect(&spes_data::Path::parse("sel_b"))
                .as_bool()
        );
        assert_eq!(
            ui.semantic_action(tree_root, SemanticAction::Collapse),
            Some(spes_ui::UiEvent::ExpandChanged {
                node: tree_root,
                expanded: false
            })
        );
        assert!(
            !ui.store()
                .expect(&spes_data::Path::parse("tree_open"))
                .as_bool()
        );
        assert_eq!(
            ui.semantic_action(name_header, SemanticAction::Sort),
            Some(spes_ui::UiEvent::SortRequested {
                node: name_header,
                direction: SortDirection::Descending
            })
        );
        assert!(
            ui.store()
                .expect(&spes_data::Path::parse("sorted"))
                .as_bool()
        );
    }

    #[test]
    fn text_runs_expose_geometry_words_lines_and_selection_round_trip() {
        let expected = "alpha beta gamma delta epsilon zeta\nsecond paragraph with enough words to wrap across lines";
        let mut ui = Ui::from_toml(
            r##"
            [data]
            text = "alpha beta gamma delta epsilon zeta\nsecond paragraph with enough words to wrap across lines"

            [ui]
            width = 220
            height = 180

            [[ui.children]]
            name = "field"
            role = "multiline_text_input"
            text = "{text}"
            width = 160
            height = 160
            pointer = true
            focusable = true
            "##,
            Size::new(220.0, 180.0),
        );
        let field = ui.document().find("field").unwrap();
        ui.set_focus(Some(field));
        let start_byte = expected.find("beta").unwrap();
        let end_byte = expected.find("across").unwrap();
        let start_grapheme = grapheme_index(expected, start_byte);
        let end_grapheme = grapheme_index(expected, end_byte);
        ui.semantic_action(
            field,
            SemanticAction::SetTextSelection {
                anchor: start_grapheme,
                focus: end_grapheme,
            },
        );
        let semantics = ui.semantics();
        let editor_node = semantics
            .nodes
            .iter()
            .find(|node| node.id == field)
            .unwrap();
        assert_eq!(
            editor_node.text_selection,
            Some(spes_ui::SemanticsTextSelection {
                anchor: start_byte,
                focus: end_byte,
            })
        );
        let (update, snapshot) = update_tree(None, &semantics, ui.scale(), true);
        check_text_run_nodes(&update, &semantics, field);
        let distinct_lines: std::collections::HashSet<usize> =
            editor_node.text_runs.iter().map(|run| run.line).collect();
        assert!(
            distinct_lines.len() >= 3,
            "wrapped multiline text spans visual lines: {distinct_lines:?}"
        );
        let text_run_count = editor_node.text_runs.len();
        let run_nodes = text_runs(&update, field, text_run_count);
        assert!(run_nodes.iter().any(|node| node.word_starts().len() > 1));
        let selection_node = find(&update, field).text_selection().unwrap();
        assert_eq!(selection_node.anchor.node, text_run_node_id(field, 0));
        let tree = Tree::new(update.clone(), true);
        let node = consumer_node(&tree, field.into());
        assert!(node.supports_text_ranges());
        assert_eq!(node.document_range().text(), expected);
        let selection = node.text_selection().expect("selection is exposed");
        assert_eq!(selection.text(), &expected[start_byte..end_byte]);
        assert!(!selection.bounding_boxes().is_empty());
        let first_line = node.line_range_from_index(0).expect("first line exists");
        assert!(!first_line.text().is_empty());
        assert!(!first_line.bounding_boxes().is_empty());
        let raw = selection.to_text_selection();
        let (semantic, mapped) = snapshot
            .action_request(
                semantic_access_node_id(field.into()),
                Action::SetTextSelection,
                Some(&ActionData::SetTextSelection(raw)),
            )
            .expect("the selection action resolves across text runs");
        assert_eq!(semantic, SemanticId::Node(field));
        assert_eq!(
            mapped,
            SemanticAction::SetTextSelection {
                anchor: start_grapheme,
                focus: end_grapheme,
            }
        );
        ui.semantic_action(
            field,
            SemanticAction::SetTextSelection {
                anchor: 0,
                focus: 0,
            },
        );
        ui.semantic_action_id(semantic, mapped);
        assert_eq!(
            ui.copy_selection().as_deref(),
            Some(&expected[start_byte..end_byte])
        );
    }

    #[test]
    fn long_text_splits_into_bounded_runs_and_maps_cross_run_selection() {
        let text = "abcdefghij".repeat(30);
        let mut ui = Ui::from_toml(
            r##"
            [data]
            text = ""

            [ui]
            width = 4000
            height = 80

            [[ui.children]]
            name = "field"
            role = "multiline_text_input"
            text = "{text}"
            width = 4000
            height = 60
            pointer = true
            focusable = true
            "##,
            Size::new(4000.0, 80.0),
        );
        ui.store_mut().set(
            &spes_data::Path::parse("text"),
            spes_data::Value::Text(text.clone()),
        );
        ui.update();
        let field = ui.document().find("field").unwrap();
        ui.set_focus(Some(field));
        ui.semantic_action(
            field,
            SemanticAction::SetTextSelection {
                anchor: 250,
                focus: 260,
            },
        );
        let semantics = ui.semantics();
        let editor_node = semantics
            .nodes
            .iter()
            .find(|node| node.id == field)
            .unwrap();
        assert_eq!(editor_node.text_runs.len(), 2);
        assert_eq!(editor_node.text_runs[0].character_lengths.len(), 255);
        assert_eq!(editor_node.text_runs[1].character_lengths.len(), 45);
        assert_eq!(editor_node.text_runs[0].line, 0);
        assert_eq!(editor_node.text_runs[1].line, 0);
        let (update, snapshot) = update_tree(None, &semantics, ui.scale(), true);
        check_text_run_nodes(&update, &semantics, field);
        let editor_access = find(&update, field);
        let selection = editor_access.text_selection().unwrap();
        assert_eq!(selection.anchor.node, text_run_node_id(field, 0));
        assert_eq!(selection.anchor.character_index, 250);
        assert_eq!(selection.focus.node, text_run_node_id(field, 1));
        assert_eq!(selection.focus.character_index, 5);
        let tree = Tree::new(update, true);
        let node = consumer_node(&tree, field.into());
        assert_eq!(node.document_range().text(), text);
        assert_eq!(node.text_selection().unwrap().text(), &text[250..260]);
        let raw = node.text_selection().unwrap().to_text_selection();
        let (semantic, mapped) = snapshot
            .action_request(
                semantic_access_node_id(field.into()),
                Action::SetTextSelection,
                Some(&ActionData::SetTextSelection(raw)),
            )
            .unwrap();
        assert_eq!(
            mapped,
            SemanticAction::SetTextSelection {
                anchor: 250,
                focus: 260,
            }
        );
        ui.semantic_action(
            field,
            SemanticAction::SetTextSelection {
                anchor: 0,
                focus: 0,
            },
        );
        ui.semantic_action_id(semantic, mapped);
        assert_eq!(ui.copy_selection().as_deref(), Some(&text[250..260]));
        let mut invalid = raw;
        invalid.focus.character_index = 46;
        assert!(
            snapshot
                .action_request(
                    semantic_access_node_id(field.into()),
                    Action::SetTextSelection,
                    Some(&ActionData::SetTextSelection(invalid)),
                )
                .is_none()
        );
    }

    #[test]
    fn unicode_graphemes_map_between_selection_offsets_and_run_indices() {
        let text = "a👨‍👩‍👧‍👦e\u{301}b你好";
        let mut ui = Ui::from_toml(
            r##"
            [data]
            text = "a👨‍👩‍👧‍👦e\u0301b你好"

            [ui]
            width = 500
            height = 60

            [[ui.children]]
            name = "field"
            role = "text_input"
            text = "{text}"
            width = 480
            height = 40
            pointer = true
            focusable = true
            "##,
            Size::new(500.0, 60.0),
        );
        let field = ui.document().find("field").unwrap();
        ui.set_focus(Some(field));
        let graphemes: Vec<&str> = text.graphemes(true).collect();
        assert_eq!(graphemes.len(), 6);
        let start_byte: usize = graphemes[..1].iter().map(|g| g.len()).sum();
        let end_byte: usize = graphemes[..4].iter().map(|g| g.len()).sum();
        ui.semantic_action(
            field,
            SemanticAction::SetTextSelection {
                anchor: 1,
                focus: 4,
            },
        );
        let semantics = ui.semantics();
        let (update, snapshot) = update_tree(None, &semantics, ui.scale(), true);
        let editor_node = semantics
            .nodes
            .iter()
            .find(|node| node.id == field)
            .unwrap();
        assert_eq!(
            editor_node.text_selection,
            Some(spes_ui::SemanticsTextSelection {
                anchor: start_byte,
                focus: end_byte,
            })
        );
        assert_eq!(
            editor_node.text_runs[0].character_lengths,
            graphemes
                .iter()
                .map(|g| u8::try_from(g.len()).unwrap())
                .collect::<Vec<_>>()
        );
        let selection = find(&update, field).text_selection().unwrap();
        assert_eq!(selection.anchor.character_index, 1);
        assert_eq!(selection.focus.character_index, 4);
        let tree = Tree::new(update, true);
        let node = consumer_node(&tree, field.into());
        assert_eq!(node.document_range().text(), text);
        let selection = node.text_selection().unwrap();
        assert_eq!(selection.text(), &text[start_byte..end_byte]);
        let raw = selection.to_text_selection();
        let (semantic, mapped) = snapshot
            .action_request(
                semantic_access_node_id(field.into()),
                Action::SetTextSelection,
                Some(&ActionData::SetTextSelection(raw)),
            )
            .unwrap();
        assert_eq!(
            mapped,
            SemanticAction::SetTextSelection {
                anchor: 1,
                focus: 4,
            }
        );
        ui.semantic_action(
            field,
            SemanticAction::SetTextSelection {
                anchor: 0,
                focus: 0,
            },
        );
        ui.semantic_action_id(semantic, mapped);
        assert_eq!(
            ui.copy_selection().as_deref(),
            Some(&text[start_byte..end_byte])
        );
    }

    #[test]
    fn rich_text_runs_expose_styles_line_links_and_keep_link_mapping() {
        let mut ui = Ui::from_toml(
            r##"
            [data.note]
            blocks = [
                { kind = "heading", level = 1, runs = [{ text = "Title" }] },
                { kind = "paragraph", runs = [
                    { text = "Plain " },
                    { text = "Bold", font_weight = 700, font_style = "italic", color = "#ff0000", background_color = "#00ff00", text_decoration = "underline" },
                    { text = " wrapped words fill the narrow column and continue onto another visual line" },
                ] },
                { kind = "paragraph", runs = [
                    { text = "See " },
                    { text = "site", link = "https://spes.dev" },
                ] },
            ]

            [ui]
            width = 220
            height = 320

            [[ui.children]]
            name = "editor"
            role = "multiline_text_input"
            text = "{note}"
            width = 180
            height = 300
            pointer = true
            focusable = true
            "##,
            Size::new(220.0, 320.0),
        );
        let editor = ui.document().find("editor").unwrap();
        ui.set_focus(Some(editor));
        let canonical = "Title\nPlain Bold wrapped words fill the narrow column and continue onto another visual line\nSee site";
        let start_byte = canonical.find("Bold wrapped").unwrap();
        let end_byte = canonical.find("site").unwrap();
        let start_grapheme = grapheme_index(canonical, start_byte);
        let end_grapheme = grapheme_index(canonical, end_byte);
        ui.semantic_action(
            editor,
            SemanticAction::SetTextSelection {
                anchor: start_grapheme,
                focus: end_grapheme,
            },
        );
        let semantics = ui.semantics();
        let editor_node = semantics
            .nodes
            .iter()
            .find(|node| node.id == editor)
            .unwrap();
        assert_eq!(editor_node.value.as_deref(), Some(canonical));
        let (update, snapshot) = update_tree(None, &semantics, ui.scale(), true);
        check_text_run_nodes(&update, &semantics, editor);
        let bold_index = editor_node
            .text_runs
            .iter()
            .position(|run| run.value == "Bold")
            .expect("the bold styled run exists");
        let bold = &text_runs(&update, editor, editor_node.text_runs.len())[bold_index];
        assert_eq!(bold.font_weight(), Some(700.0));
        assert!(bold.is_italic());
        assert_eq!(
            bold.foreground_color(),
            Some(AccessColor {
                red: 255,
                green: 0,
                blue: 0,
                alpha: 255,
            })
        );
        assert_eq!(
            bold.background_color(),
            Some(AccessColor {
                red: 0,
                green: 255,
                blue: 0,
                alpha: 255,
            })
        );
        assert_eq!(
            bold.underline().map(|decoration| decoration.style),
            Some(TextDecorationStyle::Solid)
        );
        assert_eq!(bold.font_size(), Some(16.0));
        let plain = editor_node
            .text_runs
            .iter()
            .find(|run| run.value == "Plain ")
            .expect("the plain run exists");
        assert_eq!(plain.format.weight, 400);
        let distinct_lines: std::collections::HashSet<usize> =
            editor_node.text_runs.iter().map(|run| run.line).collect();
        assert!(
            distinct_lines.len() >= 4,
            "rich blocks wrap into visual lines: {distinct_lines:?}"
        );
        let newline_runs = editor_node
            .text_runs
            .iter()
            .filter(|run| run.value.ends_with('\n'))
            .count();
        assert_eq!(newline_runs, 2);
        let link = semantics
            .nodes
            .iter()
            .find(|node| node.role == Role::Link)
            .expect("link semantics exist");
        assert_eq!(link.description.as_deref(), Some("https://spes.dev"));
        assert_eq!(
            snapshot.semantic_id(semantic_access_node_id(link.id)),
            Some(link.id)
        );
        assert_eq!(
            ui.semantic_action_id(link.id, SemanticAction::Click),
            Some(spes_ui::UiEvent::LinkActivated {
                node: editor,
                target: "https://spes.dev".to_string(),
            })
        );
        let tree = Tree::new(update, true);
        let node = consumer_node(&tree, editor.into());
        assert!(node.supports_text_ranges());
        assert_eq!(node.document_range().text(), canonical);
        let selection = node.text_selection().expect("rich selection is exposed");
        assert_eq!(selection.text(), &canonical[start_byte..end_byte]);
        assert!(!selection.bounding_boxes().is_empty());
        let raw = selection.to_text_selection();
        let (semantic, mapped) = snapshot
            .action_request(
                semantic_access_node_id(editor.into()),
                Action::SetTextSelection,
                Some(&ActionData::SetTextSelection(raw)),
            )
            .unwrap();
        assert_eq!(semantic, SemanticId::Node(editor));
        assert_eq!(
            mapped,
            SemanticAction::SetTextSelection {
                anchor: start_grapheme,
                focus: end_grapheme,
            }
        );
        ui.semantic_action(
            editor,
            SemanticAction::SetTextSelection {
                anchor: 0,
                focus: 0,
            },
        );
        ui.semantic_action_id(semantic, mapped);
        assert_eq!(
            ui.copy_selection().as_deref(),
            Some(&canonical[start_byte..end_byte])
        );
    }

    #[test]
    fn right_to_left_text_runs_keep_direction_and_geometry() {
        let mut ui = Ui::from_toml(
            r##"
            [data]
            text = "مرحبا بالعالم"

            [ui]
            width = 360
            height = 90

            [[ui.children]]
            name = "field"
            role = "text_input"
            text = "{text}"
            text_direction = "rtl"
            width = 320
            height = 48
            pointer = true
            focusable = true
            "##,
            Size::new(360.0, 90.0),
        );
        let field = ui.document().find("field").unwrap();
        ui.set_focus(Some(field));
        let (update, _) = full_update(&ui);
        let semantics = ui.semantics();
        let editor_node = semantics
            .nodes
            .iter()
            .find(|node| node.id == field)
            .unwrap();
        assert!(editor_node.text_runs.iter().all(|run| run.rtl));
        check_text_run_nodes(&update, &semantics, field);
        let node = text_runs(&update, field, editor_node.text_runs.len())[0];
        assert_eq!(
            node.text_direction(),
            Some(AccessTextDirection::RightToLeft)
        );
        let positions = node.character_positions().unwrap();
        let widths = node.character_widths().unwrap();
        assert!(positions.windows(2).all(|pair| pair[0] <= pair[1]));
        let bounds = node.bounds().unwrap();
        let bounds_width = (bounds.x1 - bounds.x0) as f32;
        assert!(positions.iter().zip(widths).all(|(position, width)| {
            *position >= 0.0 && *position + *width <= bounds_width + 1.0
        }));
    }

    #[test]
    fn empty_documents_and_fields_carry_one_empty_text_run() {
        let ui = Ui::from_toml(
            r##"
            [data]
            text = ""
            [data.note]
            blocks = []

            [ui]
            width = 240
            height = 120

            [[ui.children]]
            name = "plain"
            role = "text_input"
            text = "{text}"
            width = 160
            height = 30

            [[ui.children]]
            name = "rich"
            role = "multiline_text_input"
            text = "{note}"
            width = 160
            height = 60
            "##,
            Size::new(240.0, 120.0),
        );
        for name in ["plain", "rich"] {
            let id = ui.document().find(name).unwrap();
            let (update, _) = full_update(&ui);
            let semantics = ui.semantics();
            let editor_node = semantics.nodes.iter().find(|node| node.id == id).unwrap();
            assert_eq!(editor_node.text_runs.len(), 1);
            assert!(editor_node.text_runs[0].value.is_empty());
            assert!(editor_node.text_runs[0].character_lengths.is_empty());
            assert!(editor_node.text_runs[0].bounds.size.height > 0.0);
            check_text_run_nodes(&update, &semantics, id);
            let selection = find(&update, id).text_selection().unwrap();
            assert_eq!(selection.anchor.node, text_run_node_id(id, 0));
            assert_eq!(selection.anchor.character_index, 0);
        }
    }

    #[test]
    fn exposes_range_values_actions_and_incremental_updates() {
        let mut ui = Ui::from_toml(
            r##"
            [data]
            level = 40.0
            progress = 25.0

            [ui]
            width = 240
            height = 120

            [[ui.children]]
            name = "slider"
            role = "slider"
            value = "{level}"
            min = 0
            max = 100
            step = 5
            jump = 20
            focusable = true
            width = 120
            height = 20

            [[ui.children]]
            name = "progress"
            role = "progress"
            value = "{progress}"
            min = 0
            max = 100
            step = 1
            width = 120
            height = 10
            "##,
            Size::new(240.0, 120.0),
        );
        let slider = ui.document().find("slider").unwrap();
        let progress = ui.document().find("progress").unwrap();
        let (update, snapshot) = full_update(&ui);
        let slider_node = find(&update, slider);
        assert_eq!(slider_node.role(), AccessRole::Slider);
        assert_eq!(slider_node.numeric_value(), Some(40.0));
        assert_eq!(slider_node.min_numeric_value(), Some(0.0));
        assert_eq!(slider_node.max_numeric_value(), Some(100.0));
        assert_eq!(slider_node.numeric_value_step(), Some(5.0));
        assert_eq!(slider_node.numeric_value_jump(), Some(20.0));
        assert_eq!(
            slider_node.orientation(),
            Some(AccessOrientation::Horizontal)
        );
        assert!(slider_node.supports_action(Action::Increment));
        assert!(slider_node.supports_action(Action::Decrement));
        assert!(slider_node.supports_action(Action::SetValue));
        let progress_node = find(&update, progress);
        assert_eq!(progress_node.role(), AccessRole::ProgressIndicator);
        assert_eq!(progress_node.numeric_value(), Some(25.0));
        assert_eq!(progress_node.min_numeric_value(), Some(0.0));
        assert_eq!(progress_node.max_numeric_value(), Some(100.0));
        assert_eq!(progress_node.numeric_value_step(), Some(1.0));
        assert!(!progress_node.supports_action(Action::Increment));
        assert!(!progress_node.supports_action(Action::SetValue));

        let slider_access = semantic_access_node_id(slider.into());
        let (target, increment) = snapshot
            .action_request(slider_access, Action::Increment, None)
            .expect("increment maps to a semantic action");
        assert_eq!(increment, SemanticAction::Increment);
        assert_eq!(
            ui.semantic_action_id(target, increment),
            Some(spes_ui::UiEvent::ValueChanged {
                node: slider,
                value: 45.0
            })
        );
        let set_value = ActionData::NumericValue(77.0);
        let (target, action) = snapshot
            .action_request(slider_access, Action::SetValue, Some(&set_value))
            .expect("numeric set value maps to a semantic action");
        assert_eq!(action, SemanticAction::SetNumericValue(77.0));
        assert_eq!(
            snapshot
                .action_request(slider_access, Action::Decrement, None)
                .map(|(_, action)| action),
            Some(SemanticAction::Decrement)
        );
        let (update, _) = update_tree(Some(&snapshot), &ui.semantics(), ui.scale(), false);
        assert!(update.tree.is_none());
        assert_eq!(update.nodes.len(), 1);
        assert_eq!(update.nodes[0].0, slider_access);
        assert_eq!(update.nodes[0].1.numeric_value(), Some(45.0));
        assert_eq!(
            ui.semantic_action_id(target, action),
            Some(spes_ui::UiEvent::ValueChanged {
                node: slider,
                value: 77.0
            })
        );
        assert_eq!(
            ui.store()
                .expect(&spes_data::Path::parse("level"))
                .as_float(),
            77.0
        );
    }

    #[test]
    fn accessibility_relations_map_to_accesskit_targets() {
        let ui = Ui::from_toml(
            r##"
            [data]
            draft = ""
            level = 2.0

            [ui]
            width = 320
            height = 240
            direction = "column"

            [[ui.children]]
            name = "title"
            role = "label"
            text = "Email"

            [[ui.children]]
            name = "hint"
            role = "paragraph"
            text = "We never share it"

            [[ui.children]]
            name = "error"
            role = "alert"
            text = "Invalid email"

            [[ui.children]]
            name = "field"
            role = "text_input"
            text = "{draft}"
            focusable = true
            labelled_by = "title"
            described_by = ["hint", "error"]
            error_message = "error"
            controls = "error"
            owns = ["hint"]
            width = 160
            height = 24

            [[ui.children]]
            name = "combo"
            role = "combo_box"
            value = "{level}"
            min = 0
            max = 10
            step = 1
            active_descendant = "option"
            width = 120
            height = 24

            [[ui.children]]
            name = "option"
            role = "list_item"
            text = "Option"
            "##,
            Size::new(320.0, 240.0),
        );
        let title = ui.document().find("title").unwrap();
        let hint = ui.document().find("hint").unwrap();
        let error = ui.document().find("error").unwrap();
        let field = ui.document().find("field").unwrap();
        let combo = ui.document().find("combo").unwrap();
        let option = ui.document().find("option").unwrap();
        let (update, _) = full_update(&ui);
        let field_node = find(&update, field);
        let access = |id: NodeId| semantic_access_node_id(id.into());
        assert_eq!(field_node.labelled_by(), &[access(title)]);
        assert_eq!(field_node.described_by(), &[access(hint), access(error)]);
        assert_eq!(field_node.error_message(), Some(access(error)));
        assert_eq!(field_node.controls(), &[access(error)]);
        assert_eq!(field_node.owns(), &[access(hint)]);
        let combo_node = find(&update, combo);
        assert_eq!(combo_node.active_descendant(), Some(access(option)));
    }

    #[test]
    fn exposes_list_reorder_custom_actions_and_dispatches_them() {
        let mut ui = Ui::from_toml(
            r##"
            [data]
            items = ["a", "b", "c"]

            [ui]
            width = 160
            height = 120

            [[ui.children]]
            name = "list"
            width = 160
            height = 120
            direction = "column"
            overflow = "scroll"
            for_each = "items"
            item_extent = 30
            reorderable = true

            [[ui.children.children]]
            role = "list_item"
            width = "100%"
            height = 30
            pointer = true
            focusable = true

            [[ui.children.children.children]]
            text = "{item}"
            "##,
            Size::new(160.0, 120.0),
        );
        let list = ui.document().find("list").unwrap();
        let content = ui.document().list_content(list).unwrap();
        let first = ui.document().node(content).children()[0];
        let semantics = ui.semantics();
        let (update, snapshot) = update_tree(None, &semantics, 1.0, true);
        let node = find(&update, first);
        let custom_ids: Vec<i32> = node
            .custom_actions()
            .iter()
            .map(|custom| custom.id)
            .collect();
        assert!(custom_ids.contains(&CUSTOM_ACTION_MOVE_DOWN));
        assert!(!custom_ids.contains(&CUSTOM_ACTION_MOVE_UP));
        assert!(!custom_ids.contains(&CUSTOM_ACTION_MOVE_LEFT));
        assert!(!custom_ids.contains(&CUSTOM_ACTION_MOVE_RIGHT));
        assert_eq!(
            action(
                Action::CustomAction,
                Some(&ActionData::CustomAction(CUSTOM_ACTION_MOVE_DOWN))
            ),
            Some(SemanticAction::Reorder(ReorderDirection::Down))
        );
        let access = semantic_access_node_id(first.into());
        assert_eq!(
            snapshot.action_request(
                access,
                Action::CustomAction,
                Some(&ActionData::CustomAction(CUSTOM_ACTION_MOVE_DOWN))
            ),
            Some((
                SemanticId::Node(first),
                SemanticAction::Reorder(ReorderDirection::Down)
            ))
        );
        assert!(
            ui.semantic_action(first, SemanticAction::Reorder(ReorderDirection::Down))
                .is_none()
        );
        let order: Vec<String> = ui
            .store()
            .expect(&spes_data::Path::parse("items"))
            .as_list()
            .iter()
            .map(|item| item.as_text().to_string())
            .collect();
        assert_eq!(order, vec!["b", "a", "c"]);
        assert!(ui.take_events().iter().any(|event| matches!(
            event,
            spes_ui::UiEvent::Reorder {
                node,
                from: 0,
                to: 1,
            } if *node == list
        )));
    }

    #[test]
    fn virtual_tree_accessibility_exposes_levels_expansion_and_updates() {
        let mut ui = Ui::from_toml(
            r##"
            [data]
            nodes = [
                { id = 1, name = "Root", children = [
                    { id = 2, name = "First" },
                    { id = 3, name = "Second" },
                ] },
                { id = 4, name = "Other" },
            ]

            [ui]
            width = 240
            height = 180

            [[ui.children]]
            name = "tree"
            for_each = "nodes"
            item_extent = 28
            item_key = "id"
            overflow = "scroll"
            direction = "column"
            width = 240
            height = 140
            tree = { children = "children", indent = 14, default_expanded = true }

            [[ui.children.children]]
            role = "tree_item"

            [[ui.children.children.children]]
            text = "{item.name}"
            "##,
            Size::new(240.0, 180.0),
        );
        let semantics = ui.semantics();
        let tree_id = ui.document().find("tree").unwrap();
        let root = semantics
            .nodes
            .iter()
            .find(|node| node.role == Role::TreeItem && node.level == Some(0))
            .and_then(|node| node.id.node())
            .expect("the tree root item exists");
        let child = semantics
            .nodes
            .iter()
            .find(|node| node.role == Role::TreeItem && node.level == Some(1))
            .and_then(|node| node.id.node())
            .expect("the tree child item exists");
        let (update, snapshot) = update_tree(None, &semantics, 1.0, true);
        let tree = find(&update, tree_id);
        assert_eq!(tree.role(), AccessRole::Tree);
        let root_node = find(&update, root);
        assert_eq!(root_node.role(), AccessRole::TreeItem);
        assert_eq!(root_node.level(), Some(0));
        assert_eq!(root_node.position_in_set(), Some(0));
        assert_eq!(root_node.size_of_set(), Some(2));
        assert_eq!(root_node.is_expanded(), Some(true));
        assert!(root_node.supports_action(Action::Collapse));
        let child_node = find(&update, child);
        assert_eq!(child_node.level(), Some(1));
        assert_eq!(child_node.position_in_set(), Some(0));
        assert_eq!(child_node.size_of_set(), Some(2));
        assert_eq!(child_node.is_expanded(), None);
        let event = ui
            .semantic_action(root, SemanticAction::Collapse)
            .expect("collapsing the tree item emits an event");
        assert!(matches!(
            event,
            spes_ui::UiEvent::ExpandChanged {
                node,
                expanded: false
            } if node == root
        ));
        let semantics = ui.semantics();
        assert!(
            !semantics
                .nodes
                .iter()
                .any(|node| node.id.node() == Some(child))
        );
        let (update, _) = update_tree(Some(&snapshot), &semantics, 1.0, false);
        let root_node = find(&update, root);
        assert_eq!(root_node.is_expanded(), Some(false));
        assert!(root_node.supports_action(Action::Expand));
        assert_eq!(action(Action::Expand, None), Some(SemanticAction::Expand));
        let _ = ui.semantic_action(root, SemanticAction::Expand);
        let semantics = ui.semantics();
        let (update, _) = update_tree(None, &semantics, 1.0, true);
        assert_eq!(find(&update, root).is_expanded(), Some(true));
        assert!(
            semantics
                .nodes
                .iter()
                .any(|node| node.id.node() == Some(child))
        );
    }

    #[test]
    fn date_input_exposes_date_semantics_and_dispatches_actions() {
        let mut ui = Ui::from_toml(
            r##"
            [data]
            birthday = 2026-01-15

            [ui]
            width = 360
            height = 280

            [[ui.children]]
            name = "birthday"
            role = "date_input"
            label = "Birthday"
            value = "{birthday}"
            min = 2026-01-05
            max = 2026-01-25
            focusable = true
            pointer = true
            width = 200
            height = 34
            "##,
            Size::new(360.0, 280.0),
        );
        let field = ui.document().find("birthday").unwrap();
        let (update, _) = full_update(&ui);
        let node = find(&update, field);
        assert_eq!(node.role(), AccessRole::DateInput);
        assert_eq!(node.value(), Some("2026-01-15"));
        assert_eq!(node.has_popup(), Some(HasPopup::Dialog));
        assert_eq!(node.is_expanded(), Some(false));
        assert!(node.supports_action(Action::SetValue));
        assert!(node.supports_action(Action::Expand));
        let set_value = action(
            Action::SetValue,
            Some(&ActionData::Value("2026-01-20".into())),
        )
        .unwrap();
        assert!(ui.semantic_action(field, set_value).is_some());
        assert_eq!(
            ui.store()
                .expect(&spes_data::Path::parse("birthday"))
                .display_text(),
            "2026-01-20"
        );
        assert!(ui.semantic_action(field, SemanticAction::Expand).is_some());
        let semantics = ui.semantics();
        let (update, _) = update_tree(None, &semantics, 1.0, true);
        let node = find(&update, field);
        assert_eq!(node.is_expanded(), Some(true));
        assert_eq!(node.controls().len(), 1);
        let active = node.active_descendant().unwrap();
        let active_node = &update.nodes.iter().find(|(id, _)| *id == active).unwrap().1;
        assert_eq!(active_node.role(), AccessRole::Button);
        assert_eq!(active_node.label(), Some("January 20, 2026"));
        assert_eq!(active_node.is_selected(), Some(true));
        let dialog = semantics
            .nodes
            .iter()
            .find(|node| node.role == Role::Dialog)
            .unwrap();
        assert_eq!(
            find(&update, dialog.id).popup_for(),
            Some(semantic_access_node_id(field.into()))
        );
    }

    #[test]
    fn time_and_datetime_inputs_expose_semantics_and_actions() {
        let mut ui = Ui::from_toml(
            r##"
            [data]
            alarm = 07:30:00
            meeting = 2026-12-19T10:00:00

            [ui]
            width = 360
            height = 240

            [[ui.children]]
            name = "alarm"
            role = "time_input"
            label = "Alarm"
            value = "{alarm}"
            min = "06:00:00"
            max = "18:00:00"
            focusable = true
            pointer = true
            width = 200
            height = 34

            [[ui.children]]
            name = "meeting"
            role = "date_time_input"
            label = "Meeting"
            value = "{meeting}"
            focusable = true
            pointer = true
            width = 240
            height = 34
            "##,
            Size::new(360.0, 240.0),
        );
        let alarm = ui.document().find("alarm").unwrap();
        let meeting = ui.document().find("meeting").unwrap();
        let (update, _) = full_update(&ui);
        let alarm_node = find(&update, alarm);
        assert_eq!(alarm_node.role(), AccessRole::TimeInput);
        assert_eq!(alarm_node.value(), Some("07:30:00"));
        assert_eq!(alarm_node.has_popup(), None);
        assert!(alarm_node.supports_action(Action::Increment));
        assert!(alarm_node.supports_action(Action::Decrement));
        assert!(alarm_node.supports_action(Action::SetValue));
        let set_alarm = action(
            Action::SetValue,
            Some(&ActionData::Value("08:15:30".into())),
        )
        .unwrap();
        assert!(ui.semantic_action(alarm, set_alarm).is_some());
        assert_eq!(
            ui.store()
                .expect(&spes_data::Path::parse("alarm"))
                .display_text(),
            "08:15:30"
        );
        assert_eq!(
            action(Action::Increment, None),
            Some(SemanticAction::Increment)
        );
        assert!(
            ui.semantic_action(alarm, SemanticAction::Increment)
                .is_some()
        );
        assert_eq!(
            ui.store()
                .expect(&spes_data::Path::parse("alarm"))
                .display_text(),
            "09:15:30"
        );

        let meeting_node = find(&update, meeting);
        assert_eq!(meeting_node.role(), AccessRole::DateTimeInput);
        assert_eq!(meeting_node.value(), Some("2026-12-19T10:00:00"));
        assert!(meeting_node.supports_action(Action::Increment));
        assert!(meeting_node.supports_action(Action::Decrement));
        assert!(meeting_node.supports_action(Action::SetValue));
        let set_meeting = action(
            Action::SetValue,
            Some(&ActionData::Value("2027-01-02T03:04:05".into())),
        )
        .unwrap();
        assert!(ui.semantic_action(meeting, set_meeting).is_some());
        assert_eq!(
            ui.store()
                .expect(&spes_data::Path::parse("meeting"))
                .display_text(),
            "2027-01-02T03:04:05"
        );
    }

    #[test]
    fn select_exposes_combobox_listbox_options_and_dispatches_actions() {
        let mut ui = Ui::from_toml(
            r##"
            [data]
            fruits = [
                { label = "Apple", value = "apple" },
                { label = "Banana", value = "banana" }
            ]
            choice = "apple"

            [ui]
            width = 320
            height = 240

            [[ui.children]]
            name = "fruit"
            role = "select"
            label = "Fruit"
            options = "{fruits}"
            value = "{choice}"
            focusable = true
            width = 180
            height = 32
            "##,
            Size::new(320.0, 240.0),
        );
        let select = ui.document().find("fruit").unwrap();
        let (update, _) = full_update(&ui);
        let select_node = find(&update, select);
        assert_eq!(select_node.role(), AccessRole::ComboBox);
        assert_eq!(select_node.has_popup(), Some(HasPopup::Listbox));
        assert_eq!(select_node.is_expanded(), Some(false));
        assert_eq!(select_node.value(), Some("Apple"));
        assert!(select_node.supports_action(Action::Expand));
        let expand = action(Action::Expand, None).unwrap();
        assert!(ui.semantic_action(select, expand).is_some());
        let semantics = ui.semantics();
        let (update, _) = update_tree(None, &semantics, 1.0, true);
        let select_node = find(&update, select);
        assert_eq!(select_node.is_expanded(), Some(true));
        assert!(select_node.supports_action(Action::Collapse));
        let panel = semantics
            .nodes
            .iter()
            .find(|node| node.role == Role::ListBox)
            .unwrap();
        assert_eq!(select_node.popup_for(), None);
        assert_eq!(
            find(&update, panel.id).popup_for(),
            Some(semantic_access_node_id(select.into()))
        );
        let active = select_node.active_descendant().unwrap();
        let option_node = &update.nodes.iter().find(|(id, _)| *id == active).unwrap().1;
        assert_eq!(option_node.role(), AccessRole::ListBoxOption);
        assert_eq!(option_node.label(), Some("Apple"));
        assert_eq!(option_node.is_selected(), Some(true));
        let banana = semantics
            .nodes
            .iter()
            .find(|node| node.role == Role::Option && node.label.as_deref() == Some("Banana"))
            .unwrap();
        let banana_access = find(&update, banana.id);
        assert_eq!(banana_access.role(), AccessRole::ListBoxOption);
        assert_eq!(banana_access.is_selected(), Some(false));
        assert!(banana_access.supports_action(Action::Click));
        assert!(
            ui.semantic_action(banana.id, SemanticAction::Click)
                .is_some()
        );
        let semantics = ui.semantics();
        let (update, _) = update_tree(None, &semantics, 1.0, true);
        let select_node = find(&update, select);
        assert_eq!(select_node.value(), Some("Banana"));
        assert_eq!(select_node.is_expanded(), Some(false));
        assert_eq!(
            ui.store()
                .expect(&spes_data::Path::parse("choice"))
                .as_text(),
            "banana"
        );
    }
}
