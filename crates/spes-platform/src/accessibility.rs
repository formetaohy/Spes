use accesskit::{
    Action, ActionData, CustomAction, HasPopup, Live, Node, NodeId as AccessNodeId,
    Rect as AccessRect, Role as AccessRole, SortDirection as AccessSortDirection,
    TextDirection as AccessTextDirection, TextPosition, TextSelection, Toggled, TreeId, TreeInfo,
    TreeUpdate,
};
use spes_document::{LiveRegion, NodeId, Role, SortDirection, TextDirection};
use spes_geometry::Point;
use spes_ui::{RichNavigation, SemanticAction, SemanticId, Semantics, SemanticsNode};
use std::collections::HashMap;
use unicode_segmentation::UnicodeSegmentation;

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

#[derive(Clone, Debug)]
pub struct Snapshot {
    semantics: Semantics,
    scale: f32,
    targets: HashMap<AccessNodeId, SemanticId>,
}

impl Snapshot {
    pub fn semantic_id(&self, id: AccessNodeId) -> Option<SemanticId> {
        self.targets.get(&id).copied()
    }
}

pub fn semantic_access_node_id(id: SemanticId) -> AccessNodeId {
    match id {
        SemanticId::Node(node) => AccessNodeId(node.as_u64() << 1),
        SemanticId::Rich { editor, key } => AccessNodeId(
            (1u64 << 63) | (rich_access_hash(editor.as_u64(), key) & ((1u64 << 62) - 1)),
        ),
    }
}

fn rich_access_hash(editor: u64, key: u64) -> u64 {
    let mut hash = editor ^ 0xcbf29ce484222325;
    hash ^= key;
    hash = hash.wrapping_mul(0x100000001b3);
    hash ^= hash >> 33;
    hash = hash.wrapping_mul(0xff51afd7ed558ccd);
    hash ^ (hash >> 33)
}

pub fn text_run_node_id(id: NodeId) -> AccessNodeId {
    AccessNodeId((id.as_u64() << 1) | 1)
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
        Role::Log => AccessRole::Log,
        Role::Timer => AccessRole::Timer,
    }
}

fn scaled_rect(node: &SemanticsNode, scale: f32) -> AccessRect {
    let scale = f64::from(scale);
    AccessRect {
        x0: f64::from(node.bounds.origin.x) * scale,
        y0: f64::from(node.bounds.origin.y) * scale,
        x1: f64::from(node.bounds.right()) * scale,
        y1: f64::from(node.bounds.bottom()) * scale,
    }
}

fn cluster_index(text: &str, byte_offset: usize) -> usize {
    assert!(
        text.is_char_boundary(byte_offset),
        "a text selection offset lies on a character boundary"
    );
    let mut index = 0;
    for (start, grapheme) in text.grapheme_indices(true) {
        if byte_offset <= start {
            return index;
        }
        if byte_offset < start + grapheme.len() {
            return index;
        }
        index += 1;
    }
    assert_eq!(
        byte_offset,
        text.len(),
        "a text selection offset lies within the text"
    );
    index
}

fn build_node(node: &SemanticsNode, scale: f32) -> (Node, Option<(AccessNodeId, Node)>) {
    let mut accessibility = Node::new(role(node.role));
    accessibility.set_bounds(scaled_rect(node, scale));
    if let Some(label) = &node.label {
        accessibility.set_label(label.clone());
    }
    if let Some(value) = &node.value {
        accessibility.set_value(value.clone());
    }
    if let Some(description) = &node.description {
        accessibility.set_description(description.clone());
    }
    if let Some(placeholder) = &node.placeholder {
        accessibility.set_placeholder(placeholder.clone());
    }
    if node.hidden {
        accessibility.set_hidden();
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
    if node.has_popup {
        accessibility.set_has_popup(HasPopup::Menu);
    }
    if let Some(owner) = node.popup_for {
        accessibility.set_popup_for(semantic_access_node_id(owner));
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
    let mut text_run = None;
    if node.editable {
        let document_id = node
            .id
            .node()
            .expect("an editable semantic node belongs to a document node");
        let run_id = text_run_node_id(document_id);
        children.push(run_id);
        let text = node.value.as_deref().unwrap_or("");
        let mut lengths = Vec::new();
        for grapheme in text.graphemes(true) {
            lengths.push(
                u8::try_from(grapheme.len())
                    .expect("a grapheme cluster fits in an AccessKit character length"),
            );
        }
        let mut run = Node::new(AccessRole::TextRun);
        run.set_bounds(scaled_rect(node, scale));
        run.set_value(text.to_string());
        run.set_character_lengths(lengths);
        run.set_text_direction(match node.text_direction {
            TextDirection::Auto | TextDirection::Ltr => AccessTextDirection::LeftToRight,
            TextDirection::Rtl => AccessTextDirection::RightToLeft,
        });
        text_run = Some((run_id, run));
        if let Some(selection) = node.text_selection {
            accessibility.set_text_selection(TextSelection {
                anchor: TextPosition {
                    node: run_id,
                    character_index: cluster_index(text, selection.anchor),
                },
                focus: TextPosition {
                    node: run_id,
                    character_index: cluster_index(text, selection.focus),
                },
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
    }
    if node.editable && !node.disabled && !node.read_only {
        accessibility.add_action(Action::SetValue);
        accessibility.add_action(Action::ReplaceSelectedText);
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
    (accessibility, text_run)
}

fn push_node(nodes: &mut Vec<(AccessNodeId, Node)>, node: &SemanticsNode, scale: f32) {
    let (accessibility, text_run) = build_node(node, scale);
    nodes.push((semantic_access_node_id(node.id), accessibility));
    if let Some(run) = text_run {
        nodes.push(run);
    }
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
    for node in &semantics.nodes {
        targets.insert(semantic_access_node_id(node.id), node.id);
        if node.editable {
            let document_id = node
                .id
                .node()
                .expect("an editable semantic node belongs to a document node");
            targets.insert(text_run_node_id(document_id), node.id);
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
            _ => None,
        },
        Action::ReplaceSelectedText => match data {
            Some(ActionData::Value(text)) => {
                Some(SemanticAction::ReplaceSelectedText(text.to_string()))
            }
            _ => None,
        },
        Action::SetTextSelection => match data {
            Some(ActionData::SetTextSelection(selection)) => {
                Some(SemanticAction::SetTextSelection {
                    anchor: selection.anchor.character_index,
                    focus: selection.focus.character_index,
                })
            }
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spes_geometry::Size;
    use spes_ui::Ui;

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
        let selection = accessibility.text_selection().unwrap();
        assert_eq!(selection.anchor.node, text_run_node_id(field));
        assert_eq!(selection.anchor.character_index, 0);
        assert_eq!(selection.focus.character_index, 5);
        let run = &update
            .nodes
            .iter()
            .find(|(id, _)| *id == text_run_node_id(field))
            .unwrap()
            .1;
        assert_eq!(run.role(), AccessRole::TextRun);
        assert_eq!(run.value(), Some("Hello"));
        assert_eq!(run.character_lengths(), &[1, 1, 1, 1, 1]);
        let replace = action(
            Action::ReplaceSelectedText,
            Some(&ActionData::Value("Hi".into())),
        );
        assert_eq!(
            replace,
            Some(SemanticAction::ReplaceSelectedText("Hi".to_string()))
        );
        let selection_action = action(
            Action::SetTextSelection,
            Some(&ActionData::SetTextSelection(TextSelection {
                anchor: TextPosition {
                    node: text_run_node_id(field),
                    character_index: 1,
                },
                focus: TextPosition {
                    node: text_run_node_id(field),
                    character_index: 3,
                },
            })),
        );
        assert_eq!(
            selection_action,
            Some(SemanticAction::SetTextSelection {
                anchor: 1,
                focus: 3
            })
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
        let run = &update
            .nodes
            .iter()
            .find(|(id, _)| *id == text_run_node_id(editor))
            .expect("rich editor text run exists")
            .1;
        assert_eq!(run.value(), Some(canonical));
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
}
