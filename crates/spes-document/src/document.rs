use crate::action::{Action, ActionOp, Command};
use crate::animation::Animation;
use crate::machine::Machine;
use crate::menu::{Menu, MenuEntry};
use crate::node::{
    Binding, Node, NodeEvent, NodeId, NodeKind, NodeTemplate, SemanticMode, TableColumn,
};
use crate::query::ContainerQuery;
use crate::style::{
    Align, Dimension, Direction, Display, GridAutoFlow, GridTrack, GridTrackBreadth, Insets,
    Justify, Overflow, Position, Role, StateStyles, Style, ViewTransitionSpec,
};
use crate::theme::ThemeSet;
use crate::timer::TimerSpec;
use crate::window::WindowSpec;
use slotmap::SlotMap;
use spes_data::{Computed, Path, Scope, ScopeBinding, Template, TreeItemScope, Value};
use spes_geometry::Edges;
use spes_input::KeyChord;
use spes_locale::Catalog;
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableOverlay {
    table: NodeId,
    root: NodeId,
    header: NodeId,
    filter: NodeId,
    body: NodeId,
}

impl TableOverlay {
    pub fn table(&self) -> NodeId {
        self.table
    }

    pub fn root(&self) -> NodeId {
        self.root
    }

    pub fn header(&self) -> NodeId {
        self.header
    }

    pub fn filter(&self) -> NodeId {
        self.filter
    }

    pub fn body(&self) -> NodeId {
        self.body
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum DocumentChange {
    Added {
        parent: NodeId,
        id: NodeId,
    },
    Removed {
        parent: NodeId,
        id: NodeId,
        subtree: Vec<NodeId>,
    },
    NodeChanged(NodeId),
}

pub struct Document {
    nodes: SlotMap<NodeId, Node>,
    names: HashMap<String, NodeId>,
    root: NodeId,
    revision: u64,
    changes: Vec<DocumentChange>,
    actions: HashMap<String, Action>,
    keymap: HashMap<KeyChord, String>,
    machines: HashMap<String, Machine>,
    animations: HashMap<String, Animation>,
    queries: BTreeMap<String, ContainerQuery>,
    list_contents: HashMap<NodeId, NodeId>,
    table_overlays: HashMap<NodeId, TableOverlay>,
    theme: ThemeSet,
    menus: HashMap<String, Menu>,
    app_menu: Option<String>,
    menu_revision: u64,
    window: WindowSpec,
    catalog: Catalog,
    computed: Vec<Computed>,
    timers: BTreeMap<String, TimerSpec>,
    view_transition: ViewTransitionSpec,
}

impl Document {
    pub fn new(root: Node) -> Self {
        let mut nodes: SlotMap<NodeId, Node> = SlotMap::with_key();
        let root_id = nodes.insert(root);
        let mut document = Self {
            nodes,
            names: HashMap::new(),
            root: root_id,
            revision: 0,
            changes: Vec::new(),
            actions: HashMap::new(),
            keymap: HashMap::new(),
            machines: HashMap::new(),
            animations: HashMap::new(),
            queries: BTreeMap::new(),
            list_contents: HashMap::new(),
            table_overlays: HashMap::new(),
            theme: ThemeSet::default(),
            menus: HashMap::new(),
            app_menu: None,
            menu_revision: 0,
            window: WindowSpec::default(),
            catalog: Catalog::default(),
            computed: Vec::new(),
            timers: BTreeMap::new(),
            view_transition: ViewTransitionSpec::default(),
        };
        document.register_name(root_id);
        document
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn set_catalog(&mut self, catalog: Catalog) {
        self.catalog = catalog;
    }

    pub fn computed(&self) -> &[Computed] {
        &self.computed
    }

    pub fn set_computed(&mut self, computed: Vec<Computed>) {
        self.computed = computed;
    }

    pub fn timers(&self) -> &BTreeMap<String, TimerSpec> {
        &self.timers
    }

    pub fn set_timers(&mut self, timers: BTreeMap<String, TimerSpec>) {
        self.timers = timers;
    }

    pub fn timer(&self, name: &str) -> Option<&TimerSpec> {
        self.timers.get(name)
    }

    pub fn view_transition(&self) -> ViewTransitionSpec {
        self.view_transition
    }

    pub fn set_view_transition(&mut self, view_transition: ViewTransitionSpec) {
        self.view_transition = view_transition;
    }

    pub fn theme(&self) -> &ThemeSet {
        &self.theme
    }

    pub fn set_theme(&mut self, theme: ThemeSet) {
        self.theme = theme;
    }

    pub fn root(&self) -> NodeId {
        self.root
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn contains(&self, id: NodeId) -> bool {
        self.nodes.contains_key(id)
    }

    pub fn node(&self, id: NodeId) -> &Node {
        self.nodes
            .get(id)
            .unwrap_or_else(|| panic!("node {id:?} is not part of the document"))
    }

    pub fn find(&self, name: &str) -> Option<NodeId> {
        self.names.get(name).copied()
    }

    pub fn add_node(&mut self, parent: NodeId, node: Node) -> NodeId {
        self.node(parent);
        let id = self.nodes.insert(node);
        self.nodes[parent].push_child(id);
        self.nodes[id].attach(parent);
        self.register_name(id);
        self.revision += 1;
        self.changes.push(DocumentChange::Added { parent, id });
        id
    }

    pub fn remove_node(&mut self, id: NodeId) {
        assert!(id != self.root, "the root node cannot be removed");
        let parent = self
            .node(id)
            .parent()
            .expect("a non-root node has a parent");
        self.nodes[parent].remove_child(id);
        let mut subtree = Vec::new();
        collect_subtree(&self.nodes, id, &mut subtree);
        self.remove_subtree(id);
        self.revision += 1;
        self.changes.push(DocumentChange::Removed {
            parent,
            id,
            subtree,
        });
    }

    pub fn set_style(&mut self, id: NodeId, style: Style) {
        self.node(id);
        self.nodes[id].set_style(style);
        self.changed(id);
    }

    pub fn set_states(&mut self, id: NodeId, states: StateStyles) {
        self.node(id);
        self.nodes[id].set_states(states);
        self.changed(id);
    }

    pub fn set_text(&mut self, id: NodeId, text: Template) {
        self.node(id);
        self.nodes[id].set_text(text);
        self.changed(id);
    }

    pub fn set_label(&mut self, id: NodeId, label: Option<Template>) {
        self.node(id);
        self.nodes[id].set_label(label);
        self.changed(id);
    }

    pub fn set_visible(&mut self, id: NodeId, visible: Binding) {
        self.node(id);
        self.nodes[id].set_visible(visible);
        self.changed(id);
    }

    pub fn set_disabled(&mut self, id: NodeId, disabled: Binding) {
        self.node(id);
        self.nodes[id].set_disabled(disabled);
        self.changed(id);
    }

    pub fn set_expanded(&mut self, id: NodeId, expanded: Option<Binding>) {
        self.node(id);
        self.nodes[id].set_expanded(expanded);
        self.changed(id);
    }

    pub fn set_interactions(
        &mut self,
        actions: HashMap<String, Action>,
        keymap: HashMap<KeyChord, String>,
    ) {
        self.actions = actions;
        self.keymap = keymap;
    }

    pub fn set_machines(&mut self, machines: HashMap<String, Machine>) {
        self.machines = machines;
    }

    pub fn set_animations(&mut self, animations: HashMap<String, Animation>) {
        self.animations = animations;
    }

    pub fn set_queries(&mut self, queries: BTreeMap<String, ContainerQuery>) {
        self.queries = queries;
    }

    pub fn queries(&self) -> &BTreeMap<String, ContainerQuery> {
        &self.queries
    }

    pub fn set_menus(&mut self, menus: HashMap<String, Menu>) {
        self.menus = menus;
        self.menu_revision += 1;
    }

    pub fn set_app_menu(&mut self, app_menu: Option<String>) {
        self.app_menu = app_menu;
        self.menu_revision += 1;
    }

    pub fn set_window(&mut self, window: WindowSpec) {
        self.window = window;
        self.revision += 1;
    }

    pub fn window(&self) -> &WindowSpec {
        &self.window
    }

    pub fn menu_revision(&self) -> u64 {
        self.menu_revision
    }

    pub fn menu(&self, name: &str) -> Option<&Menu> {
        self.menus.get(name)
    }

    pub fn menus(&self) -> &HashMap<String, Menu> {
        &self.menus
    }

    pub fn app_menu(&self) -> Option<&str> {
        self.app_menu.as_deref()
    }

    pub fn animation(&self, name: &str) -> Option<&Animation> {
        self.animations.get(name)
    }

    pub fn machine(&self, name: &str) -> Option<&Machine> {
        self.machines.get(name)
    }

    pub fn action(&self, name: &str) -> Option<&Action> {
        self.actions.get(name)
    }

    pub fn has_action(&self, name: &str) -> bool {
        self.actions.contains_key(name)
    }

    pub fn has_action_or_command(&self, name: &str) -> bool {
        self.has_action(name) || Command::parse(name).is_some()
    }

    pub fn validate_interactions(&self) {
        fn check_variants(document: &Document, node: &Node, node_id: Option<NodeId>) {
            for name in node.variants().keys() {
                let query = document.queries().get(name).unwrap_or_else(|| {
                    panic!("the style variant {name:?} refers to an unknown query")
                });
                if let Some(container) = query.container()
                    && let Some(id) = node_id
                {
                    let container_id = document.find(container).unwrap_or_else(|| {
                        panic!("the query {name:?} container node {container:?} is defined")
                    });
                    let mut current = Some(id);
                    let mut contains = false;
                    while let Some(candidate) = current {
                        if candidate == container_id {
                            contains = true;
                            break;
                        }
                        current = document.node(candidate).parent();
                    }
                    assert!(
                        contains,
                        "the query {name:?} container {container:?} contains the node using its variant"
                    );
                }
            }
        }
        fn check_animation(document: &Document, animation: &Animation) {
            match animation {
                Animation::Track(track) => {
                    if let Some(container) = track.timeline.container() {
                        assert!(
                            document.find(container).is_some(),
                            "the animation timeline container {container:?} names a document node"
                        );
                    }
                }
                Animation::Group(group) => {
                    for child in &group.children {
                        check_animation(document, child);
                    }
                }
            }
        }
        for (name, query) in &self.queries {
            if let Some(container) = query.container() {
                assert!(
                    self.find(container).is_some(),
                    "the query {name:?} container {container:?} names a document node"
                );
            }
        }
        for animation in self.animations.values() {
            check_animation(self, animation);
        }
        fn check_relations(document: &Document, node: &Node) {
            for (property, names) in [
                ("labelled_by", node.labelled_by()),
                ("described_by", node.described_by()),
                ("controls", node.controls()),
                ("owns", node.owns()),
            ] {
                for name in names {
                    assert!(
                        document.find(name).is_some(),
                        "the {property} reference {name:?} names a document node"
                    );
                }
            }
            if let Some(name) = node.active_descendant() {
                assert!(
                    document.find(name).is_some(),
                    "the active_descendant reference {name:?} names a document node"
                );
            }
            if let Some(name) = node.error_message() {
                assert!(
                    document.find(name).is_some(),
                    "the error_message reference {name:?} names a document node"
                );
            }
        }
        fn check_handlers(document: &Document, node: &Node) {
            for event in NodeEvent::ALL {
                let Some(name) = node.handler(event) else {
                    continue;
                };
                assert!(
                    document.has_action_or_command(name),
                    "the {} handler {name:?} refers to an unknown action",
                    event.property()
                );
                if event == NodeEvent::Submit {
                    assert_eq!(
                        node.role(),
                        Role::Form,
                        "the submit handler belongs to a form node"
                    );
                    assert!(
                        document.has_action(name),
                        "the submit handler {name:?} refers to a named action"
                    );
                }
                if event == NodeEvent::Reorder {
                    assert!(
                        node.reorderable(),
                        "the reorder handler {name:?} requires a reorderable list"
                    );
                }
            }
        }
        fn check_node(document: &Document, node: &Node) {
            check_relations(document, node);
            check_handlers(document, node);
            if node.reorderable() {
                assert!(
                    node.list_source().is_some() && node.list_table().is_none(),
                    "reorderable applies to a non-table list container"
                );
            }
            if let Some(animation) = node.animation() {
                assert!(
                    document.animation(animation).is_some(),
                    "the animation {animation:?} is not defined"
                );
            }
            for target in node.keymap().values() {
                assert!(
                    document.has_action_or_command(target),
                    "the key binding {target:?} refers to an unknown action"
                );
            }
            for menu in [node.menu(), node.context_menu()].into_iter().flatten() {
                assert!(
                    document.menu(menu).is_some(),
                    "the node menu {menu:?} is defined"
                );
            }
            if let Some(template) = node.list_template() {
                check_template(document, template);
            }
            if let Some(table) = node.list_table() {
                check_template(document, table.header_template());
                check_template(document, table.row_template());
                check_template(document, table.cell_template());
                check_template(document, table.filter_template());
            }
        }
        fn check_template(document: &Document, template: &NodeTemplate) {
            check_variants(document, &template.node, None);
            check_relations(document, &template.node);
            check_handlers(document, &template.node);
            if template.node.reorderable() {
                assert!(
                    template.node.list_source().is_some() && template.node.list_table().is_none(),
                    "reorderable applies to a non-table list container"
                );
            }
            if let Some(popover) = template.node.popover() {
                assert!(
                    document.find(popover.anchor()).is_some(),
                    "the popover anchor {:?} names a document node",
                    popover.anchor()
                );
                if let Some(name) = popover.on_dismiss() {
                    assert!(
                        document.has_action_or_command(name),
                        "the popover dismissal handler {name:?} refers to an unknown action"
                    );
                }
            }
            if let Some(animation) = template.node.animation() {
                assert!(
                    document.animation(animation).is_some(),
                    "the animation {animation:?} is not defined"
                );
            }
            for target in template.node.keymap().values() {
                assert!(
                    document.has_action_or_command(target),
                    "the key binding {target:?} refers to an unknown action"
                );
            }
            for menu in [template.node.menu(), template.node.context_menu()]
                .into_iter()
                .flatten()
            {
                assert!(
                    document.menu(menu).is_some(),
                    "the node menu {menu:?} is defined"
                );
            }
            if let Some(nested) = template.node.list_template() {
                check_template(document, nested);
            }
            if let Some(table) = template.node.list_table() {
                check_template(document, table.header_template());
                check_template(document, table.row_template());
                check_template(document, table.cell_template());
                check_template(document, table.filter_template());
            }
            for child in &template.children {
                check_template(document, child);
            }
        }
        for id in self.preorder() {
            check_node(self, self.node(id));
            check_variants(self, self.node(id), Some(id));
            let node = self.node(id);
            if let Some(popover) = node.popover() {
                let anchor = self.find(popover.anchor()).unwrap_or_else(|| {
                    panic!(
                        "the popover anchor {:?} names a document node",
                        popover.anchor()
                    )
                });
                assert!(anchor != id, "a popover cannot anchor to itself");
                let mut current = Some(anchor);
                while let Some(candidate) = current {
                    assert!(
                        candidate != id,
                        "a popover anchor cannot be one of its descendants"
                    );
                    current = self.node(candidate).parent();
                }
                if let Some(name) = popover.on_dismiss() {
                    assert!(
                        self.has_action_or_command(name),
                        "the popover dismissal handler {name:?} refers to an unknown action"
                    );
                }
                if popover.dismissible() {
                    assert!(
                        matches!(node.visible(), Binding::Path(_)),
                        "a dismissible popover binds visible to a data path"
                    );
                }
            }
        }
        for target in self.keymap.values() {
            assert!(
                self.has_action_or_command(target),
                "the keymap binding {target:?} refers to an unknown action"
            );
        }
        if let Some(name) = &self.app_menu {
            assert!(
                self.menus.contains_key(name),
                "the application menu {name:?} is defined"
            );
        }
        if let Some(name) = self.window.close_action() {
            assert!(
                self.has_action(name),
                "the window close handler {name:?} refers to an unknown action"
            );
        }
        fn check_menu(document: &Document, menu: &Menu) {
            fn check_entries(document: &Document, entries: &[MenuEntry]) {
                for entry in entries {
                    match entry {
                        MenuEntry::Item(item) => assert!(
                            document.has_action_or_command(item.action()),
                            "the menu action {:?} is defined",
                            item.action()
                        ),
                        MenuEntry::Separator => {}
                        MenuEntry::Submenu(submenu) => check_entries(document, submenu.items()),
                    }
                }
            }
            check_entries(document, menu.items());
        }
        for menu in self.menus.values() {
            check_menu(self, menu);
        }
        for (name, action) in &self.actions {
            for operation in action.operations() {
                match operation {
                    ActionOp::Emit { machine, event } => {
                        let definition = self.machines.get(machine).unwrap_or_else(|| {
                            panic!("action {name:?} emits to the unknown machine {machine:?}")
                        });
                        assert!(
                            definition.has_event(event),
                            "action {name:?} emits the unknown event {event:?} on machine {machine:?}"
                        );
                    }
                    ActionOp::RestartTimer { timer } => {
                        assert!(
                            self.timers.contains_key(timer),
                            "action {name:?} restarts the unknown timer {timer:?}"
                        );
                    }
                    _ => {}
                }
            }
        }
        for (name, timer) in &self.timers {
            assert!(
                self.has_action_or_command(timer.action()),
                "timer {name:?} runs the unknown action {:?}",
                timer.action()
            );
        }
    }

    pub fn keymap(&self) -> &HashMap<KeyChord, String> {
        &self.keymap
    }

    pub fn take_changes(&mut self) -> Vec<DocumentChange> {
        std::mem::take(&mut self.changes)
    }

    fn changed(&mut self, id: NodeId) {
        self.revision += 1;
        self.changes.push(DocumentChange::NodeChanged(id));
    }

    pub fn preorder(&self) -> Vec<NodeId> {
        let mut order = Vec::new();
        self.collect(self.root, &mut order);
        order
    }

    pub fn subtree(&self, id: NodeId) -> Vec<NodeId> {
        let mut order = Vec::new();
        collect_subtree(&self.nodes, id, &mut order);
        order
    }

    fn collect(&self, id: NodeId, order: &mut Vec<NodeId>) {
        order.push(id);
        for child in self.node(id).children() {
            self.collect(*child, order);
        }
    }

    fn register_name(&mut self, id: NodeId) {
        let name = self.node(id).name().map(str::to_string);
        if let Some(name) = name {
            let previous = self.names.insert(name.clone(), id);
            assert!(
                previous.is_none(),
                "the node name {name:?} is used more than once"
            );
        }
    }

    fn remove_subtree(&mut self, id: NodeId) {
        let children = self.node(id).children().to_vec();
        for child in children {
            self.remove_subtree(child);
        }
        let name = self.node(id).name().map(str::to_string);
        if let Some(name) = name {
            self.names.remove(&name);
        }
        self.list_contents.remove(&id);
        self.table_overlays.remove(&id);
        self.nodes.remove(id);
    }

    pub fn list_content(&self, list_id: NodeId) -> Option<NodeId> {
        self.list_contents.get(&list_id).copied()
    }

    pub fn ensure_list_content(&mut self, list_id: NodeId, total_extent: f32) -> NodeId {
        if let Some(content) = self.list_content(list_id) {
            return content;
        }
        assert!(
            self.node(list_id).list_source().is_some(),
            "node {list_id:?} is a list container"
        );
        let style = self.list_content_style(list_id, total_extent, 0.0, 0.0);
        let mut node = Node::new_container(None).with_style(style);
        if self.node(list_id).list_tree().is_some() {
            node = node.with_semantic_mode(SemanticMode::Transparent);
        }
        let content = self.insert_silent(list_id, node);
        self.list_contents.insert(list_id, content);
        content
    }

    fn list_content_style(
        &self,
        list_id: NodeId,
        total_extent: f32,
        leading: f32,
        trailing: f32,
    ) -> Style {
        let node = self.node(list_id);
        assert!(
            node.list_source().is_some(),
            "node {list_id:?} is a list container"
        );
        let direction = node.style().direction;
        let mut style = Style {
            direction,
            justify: Justify::Start,
            align: Align::Stretch,
            position: Position::Relative,
            flex_shrink: 0.0,
            ..Style::default()
        };
        if let Some(table) = node.list_table() {
            let width: f32 = table.columns().iter().map(TableColumn::width).sum();
            style.display = Display::Block;
            style.width = Dimension::Length(width);
            style.height = Dimension::Length(total_extent);
            return style;
        }
        if let Some(columns) = node.list_columns() {
            let extent = node
                .list_extent()
                .expect("a grid list declares item_extent");
            style.display = Display::Grid;
            style.justify_items = Some(Align::Stretch);
            style.width = Dimension::Percent(100.0);
            style.height = Dimension::Length(total_extent);
            style.padding = Edges::new(leading, 0.0, trailing, 0.0);
            style.grid_template_columns = vec![
                GridTrack::MinMax(
                    GridTrackBreadth::Length(0.0),
                    GridTrackBreadth::Fraction(1.0),
                );
                columns
            ];
            style.grid_auto_rows = vec![GridTrack::Breadth(GridTrackBreadth::Length(extent))];
            style.grid_auto_flow = GridAutoFlow::Row;
            return style;
        }
        style.display = Display::Flex;
        match direction {
            Direction::Column => {
                style.width = Dimension::Percent(100.0);
                style.height = Dimension::Length(total_extent);
                style.padding = Edges::new(leading, 0.0, trailing, 0.0);
            }
            Direction::Row => {
                style.width = Dimension::Length(total_extent);
                style.height = Dimension::Percent(100.0);
                style.padding = Edges::new(0.0, trailing, 0.0, leading);
            }
        }
        style
    }

    pub fn set_list_layout(
        &mut self,
        list_id: NodeId,
        total_extent: f32,
        leading: f32,
        trailing: f32,
    ) -> bool {
        assert!(
            total_extent >= 0.0 && leading >= 0.0 && trailing >= 0.0,
            "list layout dimensions are non-negative"
        );
        let content = self
            .list_contents
            .get(&list_id)
            .copied()
            .expect("the list content is initialized");
        let style = self.list_content_style(list_id, total_extent, leading, trailing);
        if self.node(content).style() == &style {
            return false;
        }
        self.nodes[content].set_style(style);
        true
    }

    pub fn set_table_content_layout(
        &mut self,
        table_id: NodeId,
        total_width: f32,
        total_extent: f32,
    ) -> bool {
        assert!(
            total_width >= 0.0 && total_extent >= 0.0,
            "table layout dimensions are non-negative"
        );
        assert!(
            self.node(table_id).list_table().is_some(),
            "node {table_id:?} is a table container"
        );
        let content = self
            .list_contents
            .get(&table_id)
            .copied()
            .expect("the table content is initialized");
        let mut style = self.list_content_style(table_id, total_extent, 0.0, 0.0);
        style.width = Dimension::Length(total_width);
        if self.node(content).style() == &style {
            return false;
        }
        self.nodes[content].set_style(style);
        true
    }

    pub fn spawn_list_item(&mut self, list_id: NodeId, index: usize) -> NodeId {
        let content = self
            .list_contents
            .get(&list_id)
            .copied()
            .expect("the list content is initialized");
        let source = self
            .node(list_id)
            .list_source()
            .cloned()
            .unwrap_or_else(|| panic!("node {list_id:?} is a list container"));
        let extent = self.node(list_id).list_extent();
        let columns = self.node(list_id).list_columns();
        let template = self
            .node(list_id)
            .list_template()
            .expect("a list container carries a template")
            .clone();
        let direction = self.node(list_id).style().direction;
        let scope = Scope::list_item(
            self.node(list_id).scope().cloned(),
            list_id.as_u64(),
            source,
            index,
        );
        let mut node = template.node.clone().anonymous(Some(&scope));
        place_list_item(&mut node, direction, extent, columns);
        let root = self.insert_silent(content, node);
        for child in &template.children {
            self.instantiate_template(root, child, &scope);
        }
        root
    }

    pub fn rebind_list_item(&mut self, list_id: NodeId, root: NodeId, index: usize) -> Vec<NodeId> {
        let content = self
            .list_contents
            .get(&list_id)
            .copied()
            .expect("the list content is initialized");
        assert_eq!(
            self.node(root).parent(),
            Some(content),
            "the list item root is attached to the list content"
        );
        assert!(
            self.node(list_id).list_source().is_some(),
            "node {list_id:?} is a list container"
        );
        let extent = self.node(list_id).list_extent();
        let columns = self.node(list_id).list_columns();
        let direction = self.node(list_id).style().direction;
        let token = list_id.as_u64();
        let ids = self.subtree(root);
        for id in &ids {
            if let Some(scope) = self.nodes[*id].scope() {
                let scope = scope.rebind_list(token, index);
                self.nodes[*id].set_scope(Some(scope));
            }
        }
        place_list_item(&mut self.nodes[root], direction, extent, columns);
        ids
    }

    pub fn detach_list_item(&mut self, root: NodeId) -> Vec<NodeId> {
        let parent = self
            .node(root)
            .parent()
            .expect("a list item root has a parent");
        self.nodes[parent].remove_child(root);
        self.nodes[root].detach();
        self.subtree(root)
    }

    pub fn discard_list_item(&mut self, root: NodeId) -> Vec<NodeId> {
        assert!(
            self.node(root).parent().is_none(),
            "a discarded list item is detached"
        );
        let ids = self.subtree(root);
        for id in &ids {
            self.list_contents.remove(id);
            self.nodes.remove(*id);
        }
        ids
    }

    pub fn attach_list_item(&mut self, list_id: NodeId, root: NodeId, index: usize) -> Vec<NodeId> {
        let content = self
            .list_contents
            .get(&list_id)
            .copied()
            .expect("the list content is initialized");
        assert!(
            self.node(root).parent().is_none(),
            "a detached list item root has no parent"
        );
        assert!(
            self.node(list_id).list_source().is_some(),
            "node {list_id:?} is a list container"
        );
        let extent = self.node(list_id).list_extent();
        let columns = self.node(list_id).list_columns();
        let direction = self.node(list_id).style().direction;
        let token = list_id.as_u64();
        let ids = self.subtree(root);
        for id in &ids {
            if let Some(scope) = self.nodes[*id].scope() {
                let scope = scope.rebind_list(token, index);
                self.nodes[*id].set_scope(Some(scope));
            }
        }
        place_list_item(&mut self.nodes[root], direction, extent, columns);
        self.nodes[root].attach(content);
        self.nodes[content].push_child(root);
        ids
    }

    pub fn reorder_children(&mut self, parent: NodeId, order: &[NodeId]) {
        let children = self.node(parent).children().to_vec();
        assert_eq!(
            children.len(),
            order.len(),
            "reordering preserves the child count"
        );
        let unique: std::collections::HashSet<NodeId> = order.iter().copied().collect();
        assert_eq!(
            unique.len(),
            order.len(),
            "a reordered child appears only once"
        );
        for child in order {
            assert!(
                children.contains(child),
                "a reordered child {child:?} belongs to {parent:?}"
            );
        }
        self.nodes[parent].set_children(order.to_vec());
    }

    pub fn remove_list_item(&mut self, root: NodeId) -> Vec<NodeId> {
        let parent = self
            .node(root)
            .parent()
            .expect("a list item root has a parent");
        let ids = self.subtree(root);
        self.nodes[parent].remove_child(root);
        for id in &ids {
            self.list_contents.remove(id);
            self.table_overlays.remove(id);
            self.nodes.remove(*id);
        }
        ids
    }

    pub fn spawn_tree_item(&mut self, list_id: NodeId, item: &TreeItemScope) -> NodeId {
        let content = self
            .list_contents
            .get(&list_id)
            .copied()
            .expect("the tree content is initialized");
        let template = self
            .node(list_id)
            .list_template()
            .expect("a tree carries an item template")
            .clone();
        let indent = self
            .node(list_id)
            .list_tree()
            .expect("node is a tree container")
            .indent();
        let extent = self
            .node(list_id)
            .list_extent()
            .expect("a tree declares item_extent");
        let mut scope = item.clone();
        scope.token = list_id.as_u64();
        let scope = Scope::tree_item(self.node(list_id).scope().cloned(), scope);
        let base_padding = template.node.style().padding;
        let mut node = template.node.clone().anonymous(Some(&scope));
        node.set_role(Role::TreeItem);
        node.set_focusable(true);
        node.style_mut().pointer = true;
        place_list_item(
            &mut node,
            crate::style::Direction::Column,
            Some(extent),
            None,
        );
        node.style_mut().padding.left = base_padding.left + item.depth as f32 * indent;
        let root = self.insert_silent(content, node);
        for child in &template.children {
            self.instantiate_template(root, child, &scope);
        }
        root
    }

    pub fn rebind_tree_item(
        &mut self,
        list_id: NodeId,
        root: NodeId,
        item: &TreeItemScope,
    ) -> Vec<NodeId> {
        let content = self
            .list_contents
            .get(&list_id)
            .copied()
            .expect("the tree content is initialized");
        assert_eq!(
            self.node(root).parent(),
            Some(content),
            "the tree item root is attached to the tree content"
        );
        let template = self
            .node(list_id)
            .list_template()
            .expect("a tree carries an item template")
            .clone();
        let indent = self
            .node(list_id)
            .list_tree()
            .expect("node is a tree container")
            .indent();
        let extent = self
            .node(list_id)
            .list_extent()
            .expect("a tree declares item_extent");
        let mut resolved = item.clone();
        resolved.token = list_id.as_u64();
        let ids = self.subtree(root);
        for id in &ids {
            if let Some(scope) = self.nodes[*id].scope() {
                let rebound = scope.rebind_tree(&resolved);
                self.nodes[*id].set_scope(Some(rebound));
            }
        }
        let base_padding = template.node.style().padding;
        let node = &mut self.nodes[root];
        node.style_mut().padding.left = base_padding.left + item.depth as f32 * indent;
        place_list_item(node, crate::style::Direction::Column, Some(extent), None);
        ids
    }

    pub fn attach_tree_item(
        &mut self,
        list_id: NodeId,
        root: NodeId,
        item: &TreeItemScope,
    ) -> Vec<NodeId> {
        let content = self
            .list_contents
            .get(&list_id)
            .copied()
            .expect("the tree content is initialized");
        assert!(
            self.node(root).parent().is_none(),
            "a detached tree item root has no parent"
        );
        self.nodes[root].attach(content);
        self.nodes[content].push_child(root);
        self.rebind_tree_item(list_id, root, item)
    }

    pub fn table_overlay(&self, table_id: NodeId) -> Option<TableOverlay> {
        self.table_overlays.get(&table_id).copied()
    }

    pub fn ensure_table_overlay(&mut self, table_id: NodeId) -> TableOverlay {
        if let Some(overlay) = self.table_overlay(table_id) {
            return overlay;
        }
        assert!(
            self.node(table_id).list_table().is_some(),
            "node {table_id:?} is a table container"
        );
        let root_style = Style {
            display: Display::Block,
            position: Position::Absolute,
            overflow: Overflow::Hidden,
            z_index: Some(1),
            pointer: false,
            ..Style::default()
        };
        let root = self.insert_silent(
            table_id,
            Node::new_container(None)
                .with_style(root_style)
                .with_semantic_mode(SemanticMode::Transparent),
        );
        let body_style = Style {
            display: Display::Block,
            position: Position::Absolute,
            overflow: Overflow::Hidden,
            pointer: false,
            ..Style::default()
        };
        let body = self.insert_silent(
            root,
            Node::new_container(None)
                .with_style(body_style)
                .with_semantic_mode(SemanticMode::Transparent),
        );
        let header_style = Style {
            display: Display::Flex,
            direction: Direction::Row,
            position: Position::Absolute,
            overflow: Overflow::Hidden,
            z_index: Some(2),
            pointer: false,
            ..Style::default()
        };
        let header = self.insert_silent(
            root,
            Node::new_container(None)
                .with_style(header_style)
                .with_role(Some(Role::Row)),
        );
        let filter_style = Style {
            display: Display::Flex,
            direction: Direction::Row,
            position: Position::Absolute,
            overflow: Overflow::Hidden,
            z_index: Some(2),
            pointer: false,
            ..Style::default()
        };
        let filter = self.insert_silent(
            root,
            Node::new_container(None)
                .with_style(filter_style)
                .with_semantic_mode(SemanticMode::Transparent),
        );
        let overlay = TableOverlay {
            table: table_id,
            root,
            header,
            filter,
            body,
        };
        self.table_overlays.insert(table_id, overlay);
        overlay
    }

    fn table_column_bindings(column: &TableColumn, index: usize) -> BTreeMap<String, ScopeBinding> {
        let mut fields = BTreeMap::new();
        fields.insert("field".to_string(), Value::Text(column.field().to_string()));
        fields.insert("title".to_string(), Value::Text(column.title().to_string()));
        fields.insert("width".to_string(), Value::Float(f64::from(column.width())));
        fields.insert("sortable".to_string(), Value::Bool(column.sortable()));
        fields.insert("editable".to_string(), Value::Bool(column.editable()));
        fields.insert("read_only".to_string(), Value::Bool(!column.editable()));
        fields.insert(
            "filterable".to_string(),
            Value::Bool(column.filter().is_some()),
        );
        fields.insert("index".to_string(), Value::Int(index as i64));
        let mut bindings = BTreeMap::new();
        bindings.insert(
            "column".to_string(),
            ScopeBinding::Literal(Value::Table(fields)),
        );
        bindings.insert(
            "column_index".to_string(),
            ScopeBinding::Literal(Value::Int(index as i64)),
        );
        bindings
    }

    fn table_filter_bindings(column: &TableColumn, index: usize) -> BTreeMap<String, ScopeBinding> {
        let mut bindings = Self::table_column_bindings(column, index);
        if let Some(filter) = column.filter() {
            bindings.insert("filter".to_string(), ScopeBinding::Path(filter.clone()));
        }
        bindings
    }

    fn table_header_bindings(column: &TableColumn, index: usize) -> BTreeMap<String, ScopeBinding> {
        Self::table_column_bindings(column, index)
    }

    fn table_cell_bindings(column: &TableColumn, index: usize) -> BTreeMap<String, ScopeBinding> {
        let mut bindings = Self::table_column_bindings(column, index);
        bindings.insert(
            "value".to_string(),
            ScopeBinding::Path(Path::parse(&format!("item.{}", column.field()))),
        );
        bindings
    }

    fn table_root_node(mut template: Node, scope: &Scope, role: Role) -> Node {
        template.set_role(role);
        let style = template.style_mut();
        style.position = Position::Absolute;
        style.margin = Edges::ZERO;
        style.inset = Insets::default();
        style.flex_grow = 0.0;
        style.flex_shrink = 0.0;
        template.anonymous(Some(scope))
    }

    pub fn spawn_table_header_cell(&mut self, table_id: NodeId, column_index: usize) -> NodeId {
        let overlay = self
            .table_overlay(table_id)
            .expect("the table overlay is initialized");
        let table = self
            .node(table_id)
            .list_table()
            .expect("the node is a table")
            .clone();
        let column = &table.columns()[column_index];
        let bindings = Self::table_header_bindings(column, column_index);
        let scope = Scope::table_props(
            self.node(table_id).scope().cloned(),
            table_id.as_u64(),
            bindings,
        );
        let template = table.header_template().clone();
        let mut node = Self::table_root_node(template.node.clone(), &scope, Role::ColumnHeader);
        node.set_focusable(true);
        node.style_mut().pointer = true;
        let root = self.insert_silent(overlay.header(), node);
        for child in &template.children {
            self.instantiate_template(root, child, &scope);
        }
        root
    }

    pub fn spawn_table_row(
        &mut self,
        table_id: NodeId,
        row_index: usize,
        row_selectable: bool,
    ) -> NodeId {
        let overlay = self
            .table_overlay(table_id)
            .expect("the table overlay is initialized");
        let table = self
            .node(table_id)
            .list_table()
            .expect("the node is a table")
            .clone();
        let source = self
            .node(table_id)
            .list_source()
            .expect("the table carries a data source")
            .clone();
        let scope = Scope::list_item(
            self.node(table_id).scope().cloned(),
            table_id.as_u64(),
            source,
            row_index,
        );
        let template = table.row_template().clone();
        let mut node = Self::table_root_node(template.node.clone(), &scope, Role::Row);
        if row_selectable {
            node.set_focusable(true);
            node.style_mut().pointer = true;
        }
        let root = self.insert_silent(overlay.body(), node);
        for child in &template.children {
            self.instantiate_template(root, child, &scope);
        }
        root
    }

    pub fn spawn_table_cell(
        &mut self,
        table_id: NodeId,
        row_root: NodeId,
        column_index: usize,
    ) -> NodeId {
        assert_eq!(
            self.node(row_root).parent(),
            self.table_overlay(table_id).map(|overlay| overlay.body()),
            "a table cell belongs to a mounted row"
        );
        let table = self
            .node(table_id)
            .list_table()
            .expect("the node is a table")
            .clone();
        let column = &table.columns()[column_index];
        let bindings = Self::table_cell_bindings(column, column_index);
        let scope = Scope::table_props(
            self.node(row_root).scope().cloned(),
            table_id.as_u64(),
            bindings,
        );
        let template = table.cell_template().clone();
        let interactive = table.selectable()
            || table.row_selectable()
            || table.columns().iter().any(TableColumn::editable);
        let mut node = Self::table_root_node(template.node.clone(), &scope, Role::Cell);
        node.set_focusable(interactive);
        if interactive {
            node.style_mut().pointer = true;
        }
        let root = self.insert_silent(row_root, node);
        for child in &template.children {
            self.instantiate_template(root, child, &scope);
        }
        root
    }

    pub fn spawn_table_editor(&mut self, cell: NodeId, style: Style) -> NodeId {
        let scope = self
            .node(cell)
            .scope()
            .cloned()
            .expect("a table cell carries a scope");
        let mut node = Node::new_text(None, Template::parse("{value}")).with_style(style);
        node.set_role(Role::TextInput);
        node.set_focusable(true);
        node.set_scope(Some(scope));
        self.insert_silent(cell, node)
    }

    pub fn rebind_table_header_cell(
        &mut self,
        table_id: NodeId,
        cell_root: NodeId,
        column_index: usize,
    ) -> Vec<NodeId> {
        let table = self
            .node(table_id)
            .list_table()
            .expect("the node is a table")
            .clone();
        let column = &table.columns()[column_index];
        let bindings = Self::table_header_bindings(column, column_index);
        let parent = self.node(table_id).scope().cloned();
        let ids = self.subtree(cell_root);
        for id in &ids {
            if let Some(scope) = self.nodes[*id].scope().cloned() {
                let scope = scope.rebind_table_props(table_id.as_u64(), parent.as_ref(), &bindings);
                self.nodes[*id].set_scope(Some(scope));
            }
        }
        ids
    }

    pub fn spawn_table_filter_cell(&mut self, table_id: NodeId, column_index: usize) -> NodeId {
        let overlay = self
            .table_overlay(table_id)
            .expect("the table overlay is initialized");
        let table = self
            .node(table_id)
            .list_table()
            .expect("the node is a table")
            .clone();
        let column = &table.columns()[column_index];
        let bindings = Self::table_filter_bindings(column, column_index);
        let scope = Scope::table_props(
            self.node(table_id).scope().cloned(),
            table_id.as_u64(),
            bindings,
        );
        let template = table.filter_template().clone();
        let mut node = Self::table_root_node(template.node.clone(), &scope, Role::SearchInput);
        node.set_focusable(true);
        node.style_mut().pointer = true;
        let root = self.insert_silent(overlay.filter(), node);
        for child in &template.children {
            self.instantiate_template(root, child, &scope);
        }
        root
    }

    pub fn rebind_table_filter_cell(
        &mut self,
        table_id: NodeId,
        cell_root: NodeId,
        column_index: usize,
    ) -> Vec<NodeId> {
        let table = self
            .node(table_id)
            .list_table()
            .expect("the node is a table")
            .clone();
        let column = &table.columns()[column_index];
        let bindings = Self::table_filter_bindings(column, column_index);
        let parent = self.node(table_id).scope().cloned();
        let ids = self.subtree(cell_root);
        for id in &ids {
            if let Some(scope) = self.nodes[*id].scope().cloned() {
                let scope = scope.rebind_table_props(table_id.as_u64(), parent.as_ref(), &bindings);
                self.nodes[*id].set_scope(Some(scope));
            }
        }
        ids
    }

    pub fn rebind_table_cell(
        &mut self,
        table_id: NodeId,
        cell_root: NodeId,
        row_root: NodeId,
        column_index: usize,
    ) -> Vec<NodeId> {
        let table = self
            .node(table_id)
            .list_table()
            .expect("the node is a table")
            .clone();
        let column = &table.columns()[column_index];
        let bindings = Self::table_cell_bindings(column, column_index);
        let parent = self.node(row_root).scope().cloned();
        let ids = self.subtree(cell_root);
        for id in &ids {
            if let Some(scope) = self.nodes[*id].scope().cloned() {
                let scope = scope.rebind_table_props(table_id.as_u64(), parent.as_ref(), &bindings);
                self.nodes[*id].set_scope(Some(scope));
            }
        }
        ids
    }

    pub fn rebind_table_row(
        &mut self,
        table_id: NodeId,
        root: NodeId,
        row_index: usize,
    ) -> Vec<NodeId> {
        assert!(
            self.node(table_id).list_table().is_some(),
            "node {table_id:?} is a table container"
        );
        let token = table_id.as_u64();
        let ids = self.subtree(root);
        for id in &ids {
            if let Some(scope) = self.nodes[*id].scope().cloned() {
                let scope = scope.rebind_list(token, row_index);
                self.nodes[*id].set_scope(Some(scope));
            }
        }
        ids
    }

    pub fn attach_table_node(&mut self, parent: NodeId, root: NodeId) -> Vec<NodeId> {
        assert!(
            self.node(root).parent().is_none(),
            "an attached table node has no parent"
        );
        self.nodes[root].attach(parent);
        self.nodes[parent].push_child(root);
        self.subtree(root)
    }

    pub fn detach_table_subtree(&mut self, root: NodeId) -> Vec<NodeId> {
        let parent = self.node(root).parent().expect("a table node has a parent");
        self.nodes[parent].remove_child(root);
        self.nodes[root].detach();
        self.subtree(root)
    }

    pub fn discard_table_subtree(&mut self, root: NodeId) -> Vec<NodeId> {
        assert!(
            self.node(root).parent().is_none(),
            "a discarded table node is detached"
        );
        let ids = self.subtree(root);
        for id in &ids {
            self.list_contents.remove(id);
            self.table_overlays.remove(id);
            self.nodes.remove(*id);
        }
        ids
    }

    pub fn remove_table_subtree(&mut self, root: NodeId) -> Vec<NodeId> {
        let parent = self.node(root).parent().expect("a table node has a parent");
        let ids = self.subtree(root);
        self.nodes[parent].remove_child(root);
        for id in &ids {
            self.list_contents.remove(id);
            self.table_overlays.remove(id);
            self.nodes.remove(*id);
        }
        ids
    }

    fn place_table_absolute(
        &mut self,
        id: NodeId,
        left: f32,
        top: f32,
        width: f32,
        height: f32,
        frozen: Option<bool>,
    ) -> bool {
        let before = self.nodes[id].style().clone();
        let style = self.nodes[id].style_mut();
        style.position = Position::Absolute;
        style.inset = Insets {
            left: Dimension::Length(left),
            top: Dimension::Length(top),
            right: Dimension::Auto,
            bottom: Dimension::Auto,
        };
        style.margin = Edges::ZERO;
        style.width = Dimension::Length(width);
        style.height = Dimension::Length(height);
        style.flex_grow = 0.0;
        style.flex_shrink = 0.0;
        if let Some(frozen) = frozen {
            style.z_index = frozen.then_some(1);
        }
        self.nodes[id].style() != &before
    }

    pub fn place_table_overlay(
        &mut self,
        root: NodeId,
        left: f32,
        top: f32,
        width: f32,
        height: f32,
    ) -> bool {
        self.place_table_absolute(root, left, top, width, height, None)
    }

    pub fn place_table_header_row(
        &mut self,
        header: NodeId,
        left: f32,
        top: f32,
        width: f32,
        height: f32,
    ) -> bool {
        self.place_table_absolute(header, left, top, width, height, None)
    }

    pub fn place_table_filter_row(
        &mut self,
        filter: NodeId,
        left: f32,
        top: f32,
        width: f32,
        height: f32,
    ) -> bool {
        self.place_table_absolute(filter, left, top, width, height, None)
    }

    pub fn place_table_filter_cell(
        &mut self,
        cell: NodeId,
        left: f32,
        top: f32,
        width: f32,
        height: f32,
        frozen: bool,
    ) -> bool {
        self.place_table_absolute(cell, left, top, width, height, Some(frozen))
    }

    pub fn place_table_body(
        &mut self,
        body: NodeId,
        left: f32,
        top: f32,
        width: f32,
        height: f32,
    ) -> bool {
        self.place_table_absolute(body, left, top, width, height, None)
    }

    pub fn place_table_header_cell(
        &mut self,
        cell: NodeId,
        left: f32,
        top: f32,
        width: f32,
        height: f32,
        frozen: bool,
    ) -> bool {
        self.place_table_absolute(cell, left, top, width, height, Some(frozen))
    }

    pub fn place_table_row(&mut self, row: NodeId, top: f32, width: f32, height: f32) -> bool {
        self.place_table_absolute(row, 0.0, top, width, height, None)
    }

    pub fn place_table_cell(
        &mut self,
        cell: NodeId,
        left: f32,
        top: f32,
        width: f32,
        height: f32,
        frozen: bool,
    ) -> bool {
        self.place_table_absolute(cell, left, top, width, height, Some(frozen))
    }

    fn insert_silent(&mut self, parent: NodeId, node: Node) -> NodeId {
        let id = self.nodes.insert(node);
        self.nodes[parent].push_child(id);
        self.nodes[id].attach(parent);
        id
    }

    fn instantiate_template(
        &mut self,
        parent: NodeId,
        template: &NodeTemplate,
        scope: &Scope,
    ) -> NodeId {
        let node = template.node.clone().anonymous(Some(scope));
        let id = self.insert_silent(parent, node);
        for child in &template.children {
            self.instantiate_template(id, child, scope);
        }
        id
    }
}

fn collect_subtree(nodes: &SlotMap<NodeId, Node>, id: NodeId, order: &mut Vec<NodeId>) {
    order.push(id);
    for child in nodes[id].children() {
        collect_subtree(nodes, *child, order);
    }
}

fn place_list_item(
    node: &mut Node,
    direction: Direction,
    extent: Option<f32>,
    columns: Option<usize>,
) {
    let style = node.style_mut();
    style.position = Position::Relative;
    style.margin = Edges::ZERO;
    style.inset = Insets::default();
    style.flex_grow = 0.0;
    style.flex_shrink = 0.0;
    if columns.is_some() {
        style.width = Dimension::Auto;
        style.height = Dimension::Auto;
        style.min_width = Dimension::Length(0.0);
        style.min_height = Dimension::Length(0.0);
        return;
    }
    let length = |extent: Option<f32>| match extent {
        Some(value) => Dimension::Length(value),
        None => Dimension::Auto,
    };
    match direction {
        Direction::Column => {
            style.width = Dimension::Percent(100.0);
            style.height = length(extent);
        }
        Direction::Row => {
            style.width = length(extent);
            style.height = Dimension::Percent(100.0);
        }
    }
}

impl Document {
    pub fn kind_of(&self, id: NodeId) -> NodeKind {
        self.node(id).kind()
    }

    pub fn resolve(&self, store: &spes_data::Store) -> HashMap<NodeId, crate::node::ResolvedNode> {
        let mut resolved: HashMap<NodeId, crate::node::ResolvedNode> = HashMap::new();
        for id in self.preorder() {
            let parent = self.node(id).parent();
            let inherited = parent.and_then(|parent| {
                resolved
                    .get(&parent)
                    .map(|parent: &crate::node::ResolvedNode| {
                        (&parent.style, parent.effective_zoom)
                    })
            });
            let mut node = self.node(id).resolve_with_flags_and_variants_inherited(
                store,
                crate::style::StateFlags::default(),
                &[],
                inherited,
            );
            if let Some(parent) = parent
                && let Some(parent_resolved) = resolved.get(&parent)
            {
                let parent_zoom = parent_resolved.effective_zoom;
                node.apply_zoom_factor(parent_zoom);
            }
            resolved.insert(id, node);
        }
        resolved
    }
}
