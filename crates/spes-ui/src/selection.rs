use super::{Ui, UiEvent, UiResources};
use crate::input::{Key, KeyInput, KeyState, NamedKey};
use spes_data::{Value, resolve_path};
use spes_document::{Binding, NodeId, Role, SortDirection};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Collection {
    TabList,
    RadioGroup,
    List,
    Tree,
    Table,
}

fn is_visible_enabled(ui: &Ui, id: NodeId) -> bool {
    ui.resolved.get(&id).is_some_and(|resolved| {
        resolved.visible
            && !resolved.disabled
            && resolved.style.display != spes_document::Display::None
    })
}

impl Ui {
    fn set_path_bool(&mut self, id: NodeId, binding: Binding, value: bool) -> bool {
        let Binding::Path(path) = binding else {
            return false;
        };
        let resolved = resolve_path(&path, self.document.node(id).scope());
        self.store.set_exact(&resolved, Value::Bool(value))
    }

    fn set_selected_binding(&mut self, id: NodeId, value: bool) -> bool {
        let Some(binding) = self.document.node(id).selected_binding().cloned() else {
            return false;
        };
        self.set_path_bool(id, binding, value)
    }

    fn set_expanded_binding_value(&mut self, id: NodeId, value: bool) -> bool {
        let Some(binding) = self.document.node(id).expanded_binding().cloned() else {
            return false;
        };
        self.set_path_bool(id, binding, value)
    }

    fn set_checked_binding(&mut self, id: NodeId, value: bool) -> bool {
        let Some(binding) = self.document.node(id).checked_binding().cloned() else {
            return false;
        };
        self.set_path_bool(id, binding, value)
    }

    fn radio_group_members(&self, id: NodeId) -> Vec<NodeId> {
        let mut current = self.document.node(id).parent();
        let mut group = None;
        while let Some(candidate) = current {
            if self.document.node(candidate).role() == Role::RadioGroup {
                group = Some(candidate);
                break;
            }
            current = self.document.node(candidate).parent();
        }
        match group {
            Some(group) => self
                .document
                .subtree(group)
                .into_iter()
                .filter(|candidate| self.document.node(*candidate).role() == Role::Radio)
                .collect(),
            None => self
                .document
                .node(id)
                .parent()
                .map(|parent| {
                    self.document
                        .node(parent)
                        .children()
                        .iter()
                        .copied()
                        .filter(|candidate| self.document.node(*candidate).role() == Role::Radio)
                        .collect()
                })
                .unwrap_or_else(|| vec![id]),
        }
    }

    pub(crate) fn toggle_checked_with(&mut self, resources: &mut UiResources, id: NodeId) -> bool {
        if !self.document.contains(id) || !is_visible_enabled(self, id) {
            return false;
        }
        let role = self.document.node(id).role();
        if !role.is_toggle() {
            return false;
        }
        let Some(Binding::Path(_)) = self.document.node(id).checked_binding().cloned() else {
            return false;
        };
        self.store.begin_transaction("Toggle");
        let mut changed = false;
        let checked = if role == Role::Radio {
            for member in self.radio_group_members(id) {
                if member == id {
                    continue;
                }
                if self
                    .resolved
                    .get(&member)
                    .and_then(|resolved| resolved.checked)
                    == Some(true)
                {
                    changed |= self.set_checked_binding(member, false);
                }
            }
            changed |= self.set_checked_binding(id, true);
            true
        } else {
            let current = self
                .resolved
                .get(&id)
                .and_then(|resolved| resolved.checked)
                .unwrap_or(false);
            let next = !current;
            changed = self.set_checked_binding(id, next);
            next
        };
        if !changed {
            self.store.commit_transaction();
            return false;
        }
        self.update_with(resources);
        self.events
            .push(UiEvent::CheckedChanged { node: id, checked });
        self.invoke_change_action_with(resources, id);
        self.store.commit_transaction();
        true
    }

    fn is_multiselectable_parent(&self, id: NodeId) -> bool {
        self.document
            .node(id)
            .parent()
            .is_some_and(|parent| self.document.node(parent).multiselectable())
    }

    fn selection_siblings(&self, id: NodeId) -> Vec<NodeId> {
        let Some(parent) = self.document.node(id).parent() else {
            return Vec::new();
        };
        self.document
            .node(parent)
            .children()
            .iter()
            .copied()
            .filter(|child| self.document.node(*child).role().is_selectable())
            .collect()
    }

    pub(crate) fn select_item_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        additive: bool,
    ) -> Option<(NodeId, bool)> {
        if !self.document.contains(id) || !is_visible_enabled(self, id) {
            return None;
        }
        let role = self.document.node(id).role();
        if !role.is_selectable() {
            return None;
        }
        self.document.node(id).selected_binding()?;
        self.store.begin_transaction("Select");
        let current = self
            .resolved
            .get(&id)
            .and_then(|resolved| resolved.selected)
            .unwrap_or(false);
        let multi = self.is_multiselectable_parent(id);
        let mut changed = false;
        let next;
        if additive && multi {
            next = !current;
            changed = self.set_selected_binding(id, next);
        } else {
            next = true;
            let siblings = self.selection_siblings(id);
            for sibling in siblings {
                if sibling == id {
                    continue;
                }
                if self
                    .resolved
                    .get(&sibling)
                    .and_then(|resolved| resolved.selected)
                    == Some(true)
                {
                    changed |= self.set_selected_binding(sibling, false);
                }
            }
            changed |= self.set_selected_binding(id, true);
        }
        if !changed {
            self.store.commit_transaction();
            return None;
        }
        self.update_with(resources);
        self.store.commit_transaction();
        Some((id, next))
    }

    pub(crate) fn expand_item_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        expanded: bool,
    ) -> Option<UiEvent> {
        if !self.document.contains(id) || !is_visible_enabled(self, id) {
            return None;
        }
        if self.tree_nodes.contains_key(&id) {
            return self.expand_tree_node_with(resources, id, expanded);
        }
        self.document.node(id).expanded_binding()?;
        if self
            .resolved
            .get(&id)
            .and_then(|resolved| resolved.expanded)
            == Some(expanded)
        {
            return None;
        }
        self.store.begin_transaction("Expand");
        if !self.set_expanded_binding_value(id, expanded) {
            self.store.commit_transaction();
            return None;
        }
        self.update_with(resources);
        self.store.commit_transaction();
        Some(UiEvent::ExpandChanged { node: id, expanded })
    }

    pub(crate) fn next_sort_direction(&self, id: NodeId) -> SortDirection {
        self.resolved
            .get(&id)
            .and_then(|resolved| resolved.sort_direction)
            .map_or(SortDirection::Ascending, SortDirection::toggled)
    }

    pub(crate) fn sort_event_with(&mut self, resources: &mut UiResources, id: NodeId) -> UiEvent {
        let direction = self.next_sort_direction(id);
        self.invoke_click_action_with(resources, id);
        UiEvent::SortRequested {
            node: id,
            direction,
        }
    }

    fn collection_of(&self, id: NodeId) -> Option<(Collection, NodeId)> {
        let role = self.document.node(id).role();
        if role.is_header() || matches!(role, Role::Cell | Role::Row) {
            let mut current = Some(id);
            while let Some(candidate) = current {
                let candidate_role = self.document.node(candidate).role();
                if candidate_role == Role::Table {
                    return Some((Collection::Table, candidate));
                }
                current = self.document.node(candidate).parent();
            }
            return None;
        }
        match role {
            Role::Tab => self
                .document
                .node(id)
                .parent()
                .filter(|parent| self.document.node(*parent).role() == Role::TabList)
                .map(|parent| (Collection::TabList, parent)),
            Role::Radio => {
                let mut current = self.document.node(id).parent();
                while let Some(candidate) = current {
                    if self.document.node(candidate).role() == Role::RadioGroup {
                        return Some((Collection::RadioGroup, candidate));
                    }
                    current = self.document.node(candidate).parent();
                }
                self.document
                    .node(id)
                    .parent()
                    .filter(|parent| {
                        self.document.node(*parent).children().iter().any(|child| {
                            *child != id && self.document.node(*child).role() == Role::Radio
                        })
                    })
                    .map(|parent| (Collection::RadioGroup, parent))
            }
            Role::ListItem => self
                .document
                .node(id)
                .parent()
                .filter(|parent| self.document.node(*parent).role() == Role::List)
                .map(|parent| (Collection::List, parent)),
            Role::TreeItem => {
                let mut current = self.document.node(id).parent();
                while let Some(candidate) = current {
                    if self.document.node(candidate).role() == Role::Tree {
                        return Some((Collection::Tree, candidate));
                    }
                    current = self.document.node(candidate).parent();
                }
                None
            }
            _ => None,
        }
    }

    fn list_items(&self, collection: Collection, container: NodeId) -> Vec<NodeId> {
        match collection {
            Collection::TabList | Collection::List | Collection::RadioGroup => {
                let expected = match collection {
                    Collection::TabList => Role::Tab,
                    Collection::RadioGroup => Role::Radio,
                    _ => Role::ListItem,
                };
                let source = if collection == Collection::RadioGroup
                    && self.document.node(container).role() == Role::RadioGroup
                {
                    self.document.subtree(container)
                } else {
                    self.document.node(container).children().to_vec()
                };
                source
                    .into_iter()
                    .filter(|child| {
                        (collection != Collection::RadioGroup || *child != container)
                            && self.document.node(*child).role() == expected
                            && is_visible_enabled(self, *child)
                    })
                    .collect()
            }
            Collection::Tree => {
                let mut items = Vec::new();
                self.collect_tree_items(container, &mut items);
                items
            }
            Collection::Table => {
                let mut cells = Vec::new();
                let rows: Vec<NodeId> = self
                    .document
                    .node(container)
                    .children()
                    .iter()
                    .copied()
                    .filter(|child| {
                        self.document.node(*child).role() == Role::Row
                            && is_visible_enabled(self, *child)
                    })
                    .collect();
                for row in rows {
                    for child in self.document.node(row).children() {
                        if matches!(
                            self.document.node(*child).role(),
                            Role::Cell | Role::ColumnHeader | Role::RowHeader
                        ) && is_visible_enabled(self, *child)
                        {
                            cells.push(*child);
                        }
                    }
                }
                cells
            }
        }
    }

    fn collect_tree_items(&self, container: NodeId, items: &mut Vec<NodeId>) {
        for child in self.document.node(container).children() {
            if self.document.node(*child).role() != Role::TreeItem
                || !is_visible_enabled(self, *child)
            {
                continue;
            }
            items.push(*child);
            let expanded = self
                .resolved
                .get(child)
                .and_then(|resolved| resolved.expanded);
            if expanded != Some(false) {
                self.collect_tree_items(*child, items);
            }
        }
    }

    fn focus_structural_item(
        &mut self,
        resources: &mut UiResources,
        target: NodeId,
    ) -> Option<UiEvent> {
        if self.focused != Some(target) {
            self.set_focus_with(resources, Some(target));
            self.scroll_into_view(resources, target);
        }
        (self.focused == Some(target)).then_some(UiEvent::FocusChanged(Some(target)))
    }

    fn select_structural_item(
        &mut self,
        resources: &mut UiResources,
        target: NodeId,
        additive: bool,
    ) -> Option<UiEvent> {
        let (node, selected) = self.select_item_with(resources, target, additive)?;
        Some(UiEvent::SelectionChanged { node, selected })
    }

    pub(crate) fn structural_key_with(
        &mut self,
        resources: &mut UiResources,
        input: &KeyInput,
    ) -> Option<Option<UiEvent>> {
        if input.state != KeyState::Pressed {
            return None;
        }
        let focused = self.focused?;
        if self.tree_nodes.contains_key(&focused) {
            return self.virtual_tree_key_with(resources, input);
        }
        let (collection, container) = self.collection_of(focused)?;
        let items = self.list_items(collection, container);
        if matches!(
            input.key,
            Key::Named(NamedKey::Space)
                if (input.modifiers.control || input.modifiers.super_key)
                    && self.document.node(focused).role().is_selectable()
        ) {
            return Some(self.select_structural_item(resources, focused, true));
        }
        match collection {
            Collection::TabList => self.tab_key_with(resources, &items, &input.key),
            Collection::RadioGroup => self.radio_key_with(resources, &items, &input.key),
            Collection::List => self.list_key_with(resources, &items, &input.key),
            Collection::Tree => self.tree_key_with(resources, &items, &input.key),
            Collection::Table => self.table_key_with(resources, container, &items, &input.key),
        }
    }

    fn radio_key_with(
        &mut self,
        resources: &mut UiResources,
        items: &[NodeId],
        key: &Key,
    ) -> Option<Option<UiEvent>> {
        let focused = self.focused?;
        let index = items.iter().position(|item| *item == focused)?;
        let target_index = match key {
            Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowUp) => {
                (index + items.len() - 1) % items.len()
            }
            Key::Named(NamedKey::ArrowRight | NamedKey::ArrowDown) => (index + 1) % items.len(),
            Key::Named(NamedKey::Home) => 0,
            Key::Named(NamedKey::End) => items.len() - 1,
            _ => return None,
        };
        let target = items[target_index];
        if target == focused {
            return Some(None);
        }
        let event = self.focus_structural_item(resources, target);
        self.toggle_checked_with(resources, target);
        Some(event)
    }

    fn tab_key_with(
        &mut self,
        resources: &mut UiResources,
        items: &[NodeId],
        key: &Key,
    ) -> Option<Option<UiEvent>> {
        let focused = self.focused?;
        let index = items.iter().position(|item| *item == focused)?;
        let target_index = match key {
            Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowUp) => {
                (index + items.len() - 1) % items.len()
            }
            Key::Named(NamedKey::ArrowRight | NamedKey::ArrowDown) => (index + 1) % items.len(),
            Key::Named(NamedKey::Home) => 0,
            Key::Named(NamedKey::End) => items.len() - 1,
            _ => return None,
        };
        let target = items[target_index];
        if let Some(event) = self.select_structural_item(resources, target, false) {
            self.events.push(event);
        }
        let focus = self.focus_structural_item(resources, target);
        Some(focus)
    }

    fn list_key_with(
        &mut self,
        resources: &mut UiResources,
        items: &[NodeId],
        key: &Key,
    ) -> Option<Option<UiEvent>> {
        let focused = self.focused?;
        let index = items.iter().position(|item| *item == focused)?;
        let target_index = match key {
            Key::Named(NamedKey::ArrowUp) => (index + items.len() - 1) % items.len(),
            Key::Named(NamedKey::ArrowDown) => (index + 1) % items.len(),
            Key::Named(NamedKey::Home) => 0,
            Key::Named(NamedKey::End) => items.len() - 1,
            _ => return None,
        };
        let target = items[target_index];
        if target == focused {
            return Some(None);
        }
        Some(self.focus_structural_item(resources, target))
    }

    fn tree_key_with(
        &mut self,
        resources: &mut UiResources,
        items: &[NodeId],
        key: &Key,
    ) -> Option<Option<UiEvent>> {
        let focused = self.focused?;
        let index = items.iter().position(|item| *item == focused)?;
        match key {
            Key::Named(NamedKey::ArrowUp) => {
                if index == 0 {
                    return Some(None);
                }
                Some(self.focus_structural_item(resources, items[index - 1]))
            }
            Key::Named(NamedKey::ArrowDown) => {
                if index + 1 >= items.len() {
                    return Some(None);
                }
                Some(self.focus_structural_item(resources, items[index + 1]))
            }
            Key::Named(NamedKey::Home) => Some(self.focus_structural_item(resources, items[0])),
            Key::Named(NamedKey::End) => {
                Some(self.focus_structural_item(resources, items[items.len() - 1]))
            }
            Key::Named(NamedKey::ArrowRight) => {
                let expanded = self
                    .resolved
                    .get(&focused)
                    .and_then(|resolved| resolved.expanded);
                if expanded == Some(false) {
                    return Some(self.expand_item_with(resources, focused, true));
                }
                let next = items.get(index + 1).copied()?;
                let mut ancestor = self.document.node(next).parent();
                let mut descendant = false;
                while let Some(candidate) = ancestor {
                    if candidate == focused {
                        descendant = true;
                        break;
                    }
                    if self.document.node(candidate).role() == Role::Tree {
                        break;
                    }
                    ancestor = self.document.node(candidate).parent();
                }
                Some(if descendant {
                    self.focus_structural_item(resources, next)
                } else {
                    None
                })
            }
            Key::Named(NamedKey::ArrowLeft) => {
                let expanded = self
                    .resolved
                    .get(&focused)
                    .and_then(|resolved| resolved.expanded);
                if expanded == Some(true) {
                    return Some(self.expand_item_with(resources, focused, false));
                }
                let mut ancestor = self.document.node(focused).parent();
                while let Some(candidate) = ancestor {
                    if self.document.node(candidate).role() == Role::TreeItem {
                        return Some(self.focus_structural_item(resources, candidate));
                    }
                    if self.document.node(candidate).role() == Role::Tree {
                        break;
                    }
                    ancestor = self.document.node(candidate).parent();
                }
                Some(None)
            }
            _ => None,
        }
    }

    fn table_key_with(
        &mut self,
        resources: &mut UiResources,
        container: NodeId,
        items: &[NodeId],
        key: &Key,
    ) -> Option<Option<UiEvent>> {
        let focused = self.focused?;
        let rows: Vec<Vec<NodeId>> = self
            .document
            .node(container)
            .children()
            .iter()
            .copied()
            .filter(|child| self.document.node(*child).role() == Role::Row)
            .map(|row| {
                self.document
                    .node(row)
                    .children()
                    .iter()
                    .copied()
                    .filter(|cell| items.contains(cell))
                    .collect()
            })
            .filter(|row: &Vec<NodeId>| !row.is_empty())
            .collect();
        let mut position = None;
        for (row_index, row) in rows.iter().enumerate() {
            if let Some(column_index) = row.iter().position(|cell| *cell == focused) {
                position = Some((row_index, column_index));
                break;
            }
        }
        let (row_index, column_index) = position?;
        let target = match key {
            Key::Named(NamedKey::ArrowLeft) => {
                if column_index == 0 {
                    return Some(None);
                }
                rows[row_index][column_index - 1]
            }
            Key::Named(NamedKey::ArrowRight) => {
                if column_index + 1 >= rows[row_index].len() {
                    return Some(None);
                }
                rows[row_index][column_index + 1]
            }
            Key::Named(NamedKey::Home) => rows[row_index][0],
            Key::Named(NamedKey::End) => *rows[row_index].last().expect("a table row has cells"),
            Key::Named(NamedKey::ArrowUp) => {
                if row_index == 0 {
                    return Some(None);
                }
                let row = &rows[row_index - 1];
                if row.is_empty() {
                    return Some(None);
                }
                row[column_index.min(row.len() - 1)]
            }
            Key::Named(NamedKey::ArrowDown) => {
                if row_index + 1 >= rows.len() {
                    return Some(None);
                }
                let row = &rows[row_index + 1];
                if row.is_empty() {
                    return Some(None);
                }
                row[column_index.min(row.len() - 1)]
            }
            _ => return None,
        };
        if target == focused {
            return Some(None);
        }
        Some(self.focus_structural_item(resources, target))
    }
}

#[cfg(test)]
mod tests {
    use crate::{Key, KeyInput, KeyState, NamedKey, SemanticAction, Ui, UiEvent};
    use spes_data::{Path, Value};
    use spes_geometry::{Point, Size};

    const CONTROLS: &str = r##"
        [data]
        flag = false
        enabled = false
        choice_a = true
        choice_b = false
        changes = 0
        name = ""

        [actions]
        bump = { add = { path = "changes", by = 1 } }

        [ui]
        width = 400
        height = 300

        [[ui.children]]
        name = "check"
        role = "checkbox"
        checked = "{flag}"
        on_change = "bump"
        width = 40
        height = 40

        [[ui.children]]
        name = "switch"
        role = "switch"
        checked = "{enabled}"
        on_change = "bump"
        focusable = true
        width = 40
        height = 40

        [[ui.children]]
        name = "group"
        role = "radio_group"
        direction = "column"

        [[ui.children.children]]
        name = "a"
        role = "radio"
        checked = "{choice_a}"
        on_change = "bump"
        width = 30
        height = 30

        [[ui.children.children]]
        name = "b"
        role = "radio"
        checked = "{choice_b}"
        on_change = "bump"
        width = 30
        height = 30

        [[ui.children]]
        name = "field"
        role = "text_input"
        text = "{name}"
        on_change = "bump"
        focusable = true
        width = 120
        height = 30
    "##;

    #[test]
    fn toggles_flip_checked_bindings_and_fire_change_actions() {
        let mut ui = Ui::from_toml(CONTROLS, Size::new(400.0, 300.0));
        let check = ui.document().find("check").unwrap();
        let switch = ui.document().find("switch").unwrap();
        let a = ui.document().find("a").unwrap();
        let b = ui.document().find("b").unwrap();
        let center = Point::new(20.0, 20.0);
        ui.pointer_down(center);
        assert_eq!(ui.pointer_up(center), Some(UiEvent::Click(check)));
        assert!(ui.store().expect(&Path::parse("flag")).as_bool());
        let events = ui.take_events();
        assert!(events.iter().any(|event| matches!(
            event,
            UiEvent::CheckedChanged { node, checked: true } if *node == check
        )));
        assert!(events.iter().any(|event| matches!(
            event,
            UiEvent::Action { name, target: Some(target) } if name == "bump" && *target == check
        )));
        assert_eq!(ui.store().expect(&Path::parse("changes")).as_int(), 1);

        assert_eq!(
            ui.semantic_action(check, SemanticAction::Click),
            Some(UiEvent::Click(check))
        );
        assert!(!ui.store().expect(&Path::parse("flag")).as_bool());
        assert_eq!(ui.store().expect(&Path::parse("changes")).as_int(), 2);

        ui.set_focus(Some(switch));
        let space = KeyInput::new(Key::Named(NamedKey::Space), KeyState::Pressed);
        ui.key(space.clone());
        assert_eq!(
            ui.key(KeyInput::new(
                Key::Named(NamedKey::Space),
                KeyState::Released
            )),
            Some(UiEvent::Click(switch))
        );
        assert!(ui.store().expect(&Path::parse("enabled")).as_bool());

        let b_rect = *ui.rect(b).unwrap();
        let b_center = Point::new(
            b_rect.origin.x + b_rect.size.width * 0.5,
            b_rect.origin.y + b_rect.size.height * 0.5,
        );
        ui.pointer_down(b_center);
        assert_eq!(ui.pointer_up(b_center), Some(UiEvent::Click(b)));
        assert!(!ui.store().expect(&Path::parse("choice_a")).as_bool());
        assert!(ui.store().expect(&Path::parse("choice_b")).as_bool());
        assert_eq!(ui.store().expect(&Path::parse("changes")).as_int(), 4);

        let a_rect = *ui.rect(a).unwrap();
        let a_center = Point::new(
            a_rect.origin.x + a_rect.size.width * 0.5,
            a_rect.origin.y + a_rect.size.height * 0.5,
        );
        ui.pointer_down(a_center);
        assert_eq!(ui.pointer_up(a_center), Some(UiEvent::Click(a)));
        assert!(ui.store().expect(&Path::parse("choice_a")).as_bool());
        assert!(!ui.store().expect(&Path::parse("choice_b")).as_bool());
        assert_eq!(ui.store().expect(&Path::parse("changes")).as_int(), 5);
    }

    #[test]
    fn text_change_invokes_on_change_action() {
        let mut ui = Ui::from_toml(CONTROLS, Size::new(400.0, 300.0));
        let field = ui.document().find("field").unwrap();
        ui.set_focus(Some(field));
        ui.key(KeyInput::new(
            Key::Character("A".to_string()),
            KeyState::Pressed,
        ));
        ui.key(KeyInput::new(
            Key::Character("B".to_string()),
            KeyState::Pressed,
        ));
        assert_eq!(ui.store().expect(&Path::parse("name")).display_text(), "AB");
        assert_eq!(ui.store().expect(&Path::parse("changes")).as_int(), 2);
        assert!(ui.take_events().iter().any(|event| matches!(
            event,
            UiEvent::Action { name, target: Some(target) } if name == "bump" && *target == field
        )));
        ui.store_mut()
            .set(&Path::parse("name"), Value::Text("CD".to_string()));
        ui.update();
        assert_eq!(ui.store().expect(&Path::parse("name")).display_text(), "CD");
    }
}
