use super::{Ui, UiEvent, UiResources, sanitize_single_line};
use crate::input::{Key, KeyInput, KeyState, Modifiers, NamedKey};
use crate::rich::RichCommand;
use spes_data::{Path, Scope, ScopeBinding, TextAlign, Value};
use spes_document::{ActionOp, Command, Display, NodeEvent, NodeId};
use spes_text::{EditorMotion, RichBlockKind, RichTextEditor};
use std::collections::BTreeMap;

enum EditableOutcome {
    Consumed(Option<UiEvent>),
    Unhandled,
}

impl Ui {
    pub fn invoke_action(&mut self, name: &str, target: Option<NodeId>) -> bool {
        self.with_resources(|ui, resources| ui.invoke_action_with(resources, name, target))
    }

    pub(crate) fn invoke_action_with(
        &mut self,
        resources: &mut UiResources,
        name: &str,
        target: Option<NodeId>,
    ) -> bool {
        self.invoke_action_payload_with(resources, name, target, None)
    }

    pub(crate) fn invoke_action_payload_with(
        &mut self,
        resources: &mut UiResources,
        name: &str,
        target: Option<NodeId>,
        payload: Option<Value>,
    ) -> bool {
        self.invoke_action_payload_inner_with(resources, name, target, payload, true)
    }

    pub(crate) fn invoke_action_payload_untracked_with(
        &mut self,
        resources: &mut UiResources,
        name: &str,
        target: Option<NodeId>,
        payload: Option<Value>,
    ) -> bool {
        self.invoke_action_payload_inner_with(resources, name, target, payload, false)
    }

    fn invoke_action_payload_inner_with(
        &mut self,
        resources: &mut UiResources,
        name: &str,
        target: Option<NodeId>,
        payload: Option<Value>,
        record_history: bool,
    ) -> bool {
        if let Some(rest) = name.strip_prefix(crate::spell::MENU_SPELL_ACTION_PREFIX) {
            let mut parts = rest.split(':');
            let issue_index: usize = parts
                .next()
                .and_then(|value| value.parse().ok())
                .expect("a spelling menu action names its issue index");
            let suggestion_index: usize = parts
                .next()
                .and_then(|value| value.parse().ok())
                .expect("a spelling menu action names its suggestion index");
            assert!(
                parts.next().is_none(),
                "a spelling menu action carries issue and suggestion indices"
            );
            return self.apply_spelling_menu_action(resources, issue_index, suggestion_index);
        }
        if !self.document.has_action(name) {
            let command = Command::parse(name).unwrap_or_else(|| panic!("unknown action {name:?}"));
            self.finish_edit_session();
            let changed = match command {
                Command::Undo => self.undo_with(resources),
                Command::Redo => self.redo_with(resources),
                Command::SelectAll => self.select_all_with(resources),
                Command::Copy => {
                    if let Some(data) = self.selection_transfer() {
                        self.events.push(UiEvent::CopyRequested(data));
                        true
                    } else {
                        false
                    }
                }
                Command::Cut => {
                    if let Some(data) = self.selection_transfer() {
                        let cut = self.cut_selection_with(resources).is_some();
                        if cut {
                            self.events.push(UiEvent::CutRequested(data));
                        }
                        cut
                    } else {
                        false
                    }
                }
                Command::Paste => {
                    if self.focused.is_some_and(|id| {
                        self.is_editable_enabled(id) || self.table_cell_focus(id).is_some()
                    }) {
                        self.events.push(UiEvent::PasteRequested);
                        true
                    } else {
                        false
                    }
                }
                Command::Submit => self.submit_form_with(resources, target),
                command => self.apply_editing_command_with(resources, command),
            };
            self.events.push(UiEvent::Action {
                name: name.to_string(),
                target,
            });
            return changed;
        }
        let operations = self
            .document
            .action(name)
            .unwrap_or_else(|| panic!("unknown action {name:?}"))
            .operations()
            .to_vec();
        let base_scope = target.and_then(|id| {
            assert!(
                self.document.contains(id),
                "the action target {id:?} is part of the document"
            );
            self.document.node(id).scope().cloned()
        });
        let scope = match payload {
            Some(payload) => {
                let mut bindings = BTreeMap::new();
                bindings.insert("event".to_string(), ScopeBinding::Literal(payload));
                Some(Scope::props(base_scope, bindings))
            }
            None => base_scope,
        };
        let mut changed = false;
        self.finish_edit_session();
        if record_history {
            self.store.begin_transaction(name.to_string());
        }
        for operation in &operations {
            match operation {
                ActionOp::Emit { machine, event } => {
                    changed |= self.emit_machine(machine, event);
                }
                ActionOp::RestartTimer { timer } => {
                    changed |= self.restart_timer(timer);
                }
                _ => {
                    changed |= operation.apply(&mut self.store, scope.as_ref());
                }
            }
        }
        self.events.push(UiEvent::Action {
            name: name.to_string(),
            target,
        });
        self.update_with(resources);
        if record_history {
            self.store.commit_transaction();
        }
        changed
    }

    fn apply_editing_command_with(
        &mut self,
        resources: &mut UiResources,
        command: Command,
    ) -> bool {
        let Some(id) = self.command_target_node() else {
            return false;
        };
        match command {
            Command::FindNext => self.find_command_search_with(resources, id, true),
            Command::FindPrevious => self.find_command_search_with(resources, id, false),
            Command::Bold => self.toggle_selection_style(resources, id, 'b'),
            Command::Italic => self.toggle_selection_style(resources, id, 'i'),
            Command::Underline => self.toggle_selection_style(resources, id, 'u'),
            Command::Strikethrough => self.toggle_selection_style(resources, id, 's'),
            Command::ClearFormatting => {
                if self.is_rich_node(id) {
                    return self.rich_command_with(resources, id, RichCommand::ClearFormatting);
                }
                if self.document.node(id).role().is_password() {
                    return false;
                }
                let Some(editor) = self.editors.get_mut(&id) else {
                    return false;
                };
                if !editor.clear_formatting() {
                    return false;
                }
                self.finish_edit_session();
                self.commit_editor_isolated(resources, id);
                true
            }
            Command::Paragraph => self.rich_command_with(
                resources,
                id,
                RichCommand::SetBlock(RichBlockKind::Paragraph),
            ),
            Command::Heading(level) => self.rich_command_with(
                resources,
                id,
                RichCommand::SetBlock(RichBlockKind::Heading(level)),
            ),
            Command::BulletList => self.rich_command_with(
                resources,
                id,
                RichCommand::SetBlock(RichBlockKind::List { ordered: false }),
            ),
            Command::NumberedList => self.rich_command_with(
                resources,
                id,
                RichCommand::SetBlock(RichBlockKind::List { ordered: true }),
            ),
            Command::Quote => {
                self.rich_command_with(resources, id, RichCommand::SetBlock(RichBlockKind::Quote))
            }
            Command::CodeBlock => {
                self.rich_command_with(resources, id, RichCommand::SetBlock(RichBlockKind::Code))
            }
            Command::AlignLeft => self.rich_command_with(
                resources,
                id,
                RichCommand::SetAlignment(Some(TextAlign::Left)),
            ),
            Command::AlignCenter => self.rich_command_with(
                resources,
                id,
                RichCommand::SetAlignment(Some(TextAlign::Center)),
            ),
            Command::AlignRight => self.rich_command_with(
                resources,
                id,
                RichCommand::SetAlignment(Some(TextAlign::Right)),
            ),
            Command::AlignJustify => self.rich_command_with(
                resources,
                id,
                RichCommand::SetAlignment(Some(TextAlign::Justify)),
            ),
            Command::AlignDefault => {
                self.rich_command_with(resources, id, RichCommand::SetAlignment(None))
            }
            Command::IndentList => self.rich_command_with(resources, id, RichCommand::IndentList),
            Command::OutdentList => self.rich_command_with(resources, id, RichCommand::OutdentList),
            Command::InsertTable { rows, columns } => {
                self.rich_command_with(resources, id, RichCommand::InsertTable { rows, columns })
            }
            Command::TableRowAbove => {
                self.rich_command_with(resources, id, RichCommand::InsertTableRowAbove)
            }
            Command::TableRowBelow => {
                self.rich_command_with(resources, id, RichCommand::InsertTableRowBelow)
            }
            Command::TableColumnBefore => {
                self.rich_command_with(resources, id, RichCommand::InsertTableColumnBefore)
            }
            Command::TableColumnAfter => {
                self.rich_command_with(resources, id, RichCommand::InsertTableColumnAfter)
            }
            Command::TableRemoveRow => {
                self.rich_command_with(resources, id, RichCommand::RemoveTableRow)
            }
            Command::TableRemoveColumn => {
                self.rich_command_with(resources, id, RichCommand::RemoveTableColumn)
            }
            Command::TableToggleHeader => {
                self.rich_command_with(resources, id, RichCommand::ToggleTableHeaderRow)
            }
            Command::TableColumnAlignLeft => self.rich_command_with(
                resources,
                id,
                RichCommand::SetTableColumnAlignment(Some(TextAlign::Left)),
            ),
            Command::TableColumnAlignCenter => self.rich_command_with(
                resources,
                id,
                RichCommand::SetTableColumnAlignment(Some(TextAlign::Center)),
            ),
            Command::TableColumnAlignRight => self.rich_command_with(
                resources,
                id,
                RichCommand::SetTableColumnAlignment(Some(TextAlign::Right)),
            ),
            Command::TableColumnAlignDefault => {
                self.rich_command_with(resources, id, RichCommand::SetTableColumnAlignment(None))
            }
            Command::Undo
            | Command::Redo
            | Command::SelectAll
            | Command::Copy
            | Command::Cut
            | Command::Paste
            | Command::Submit => {
                unreachable!("editing commands exclude document commands")
            }
        }
    }

    fn emit_machine(&mut self, machine: &str, event: &str) -> bool {
        let current = self.machine_state(machine).to_string();
        let target = self
            .document
            .machine(machine)
            .unwrap_or_else(|| panic!("the machine {machine:?} is defined"))
            .transition(&current, event)
            .to_string();
        let base = format!("machines.{machine}");
        if current == target {
            return false;
        }
        let mut changed = self.store.set(
            &Path::parse(&format!("{base}.state")),
            Value::Text(target.clone()),
        );
        changed |= self.store.set(
            &Path::parse(&format!("{base}.{current}")),
            Value::Bool(false),
        );
        changed |= self
            .store
            .set(&Path::parse(&format!("{base}.{target}")), Value::Bool(true));
        changed
    }

    pub(crate) fn invoke_click_action_with(&mut self, resources: &mut UiResources, id: NodeId) {
        let mut current = Some(id);
        let mut action = None;
        while let Some(candidate) = current {
            if let Some(name) = self.document.node(candidate).on_click() {
                action = Some(name.to_string());
                break;
            }
            current = self.document.node(candidate).parent();
        }
        if let Some(name) = action {
            self.invoke_action_with(resources, &name, Some(id));
        }
    }

    pub(crate) fn invoke_change_action_with(&mut self, resources: &mut UiResources, id: NodeId) {
        let mut current = Some(id);
        let mut action = None;
        while let Some(candidate) = current {
            if let Some(name) = self.document.node(candidate).on_change() {
                action = Some(name.to_string());
                break;
            }
            current = self.document.node(candidate).parent();
        }
        if let Some(name) = action {
            self.invoke_action_with(resources, &name, Some(id));
        }
    }

    fn click_event_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        modifiers: Modifiers,
    ) -> UiEvent {
        if self.select_overlay_contains(id) || self.date_overlay_contains(id) {
            return UiEvent::Click(id);
        }
        let role = self.document.node(id).role();
        if role.is_link()
            && let Some(target) = self
                .resolved
                .get(&id)
                .and_then(|resolved| resolved.href.clone())
        {
            self.invoke_click_action_with(resources, id);
            return UiEvent::LinkActivated { node: id, target };
        }
        if role.is_select() {
            self.open_select_with(resources, id);
            return UiEvent::Click(id);
        }
        if role.is_date_input() {
            self.open_date_with(resources, id);
            return UiEvent::Click(id);
        }
        if role.is_header() {
            if let Some(event) = self.table_header_sort_with(resources, id) {
                return event;
            }
            return self.sort_event_with(resources, id);
        }
        if self.table_cell_select_with(resources, id, modifiers) {
            self.invoke_click_action_with(resources, id);
            return UiEvent::Click(id);
        }
        if self
            .table_row_select_with(resources, id, modifiers)
            .is_some()
        {
            self.invoke_click_action_with(resources, id);
            return UiEvent::Click(id);
        }
        if role.is_toggle() {
            self.toggle_checked_with(resources, id);
        }
        if role.is_selectable() {
            let additive = modifiers.control || modifiers.super_key;
            if let Some((node, selected)) = self.select_item_with(resources, id, additive) {
                self.events
                    .push(UiEvent::SelectionChanged { node, selected });
            }
        }
        self.invoke_click_action_with(resources, id);
        UiEvent::Click(id)
    }

    pub(crate) fn trigger_click_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        modifiers: Modifiers,
    ) -> UiEvent {
        self.click_event_with(resources, id, modifiers)
    }

    fn node_binding(&self, input: &KeyInput) -> Option<String> {
        let mut current = self.focused;
        while let Some(id) = current {
            let node = self.document.node(id);
            for (chord, action) in node.keymap() {
                if chord.matches(input) {
                    return Some(action.clone());
                }
            }
            current = node.parent();
        }
        None
    }

    fn global_binding(&self, input: &KeyInput) -> Option<String> {
        self.document
            .keymap()
            .iter()
            .find(|(chord, _)| chord.matches(input))
            .map(|(_, action)| action.clone())
    }

    fn access_key_with(&mut self, resources: &mut UiResources, key: char) -> Option<UiEvent> {
        let lowered: Vec<char> = key.to_lowercase().collect();
        let id = self.document.preorder().into_iter().find(|id| {
            let node = self.document.node(*id);
            let matches = node
                .access_key()
                .and_then(|access| access.chars().next())
                .is_some_and(|access| access.to_lowercase().collect::<Vec<_>>() == lowered);
            if !matches || !self.in_focus_scope(*id) {
                return false;
            }
            self.resolved.get(id).is_some_and(|resolved| {
                resolved.visible && !resolved.disabled && resolved.style.display != Display::None
            })
        })?;
        if self.is_focusable_node(id) {
            self.set_focus_with(resources, Some(id));
        }
        Some(self.click_event_with(resources, id, Modifiers::default()))
    }

    pub fn key(&mut self, input: KeyInput) -> Option<UiEvent> {
        self.with_resources(|ui, resources| ui.key_with(resources, input))
    }

    fn key_event_handler_with(&mut self, input: &KeyInput, event: NodeEvent) -> bool {
        let Some(focused) = self.focused else {
            return false;
        };
        if !self.document.contains(focused) || self.resolve_handler(focused, event).is_none() {
            return false;
        }
        let payload = self.key_event_payload(event, focused, input);
        self.queue_callback(focused, event, payload);
        true
    }

    fn key_with(&mut self, resources: &mut UiResources, input: KeyInput) -> Option<UiEvent> {
        self.update_with(resources);
        if self.menu_overlay.is_some() {
            return self.menu_key_with(resources, input);
        }
        if self.select_overlay.is_some()
            && let Some(event) = self.select_overlay_key_with(resources, &input)
        {
            return event;
        }
        if self.date_overlay.is_some()
            && let Some(event) = self.date_overlay_key_with(resources, &input)
        {
            return event;
        }
        if input.state == KeyState::Pressed && self.menu_bar_mnemonic_with(resources, &input) {
            return None;
        }
        if input.state == KeyState::Pressed
            && !input.repeat
            && input.modifiers.alt
            && !input.modifiers.control
            && !input.modifiers.super_key
            && let Key::Character(text) = &input.key
            && text.chars().count() == 1
        {
            let character = text
                .chars()
                .next()
                .expect("the access key character exists");
            if let Some(event) = self.access_key_with(resources, character) {
                return Some(event);
            }
        }
        let editable = self.focused.filter(|id| self.is_editable_enabled(*id));
        if let Some(id) = editable {
            match input.state {
                KeyState::Pressed => {
                    if let EditableOutcome::Consumed(event) =
                        self.key_editable(resources, id, &input)
                    {
                        return event;
                    }
                }
                KeyState::Released => return None,
            }
        }
        if let Some(event) = self.select_key_with(resources, &input) {
            return event;
        }
        if let Some(event) = self.temporal_input_key_with(resources, &input) {
            return event;
        }
        if let Some(event) = self.date_input_key_with(resources, &input) {
            return event;
        }
        if input.state == KeyState::Released {
            if self.key_event_handler_with(&input, NodeEvent::KeyUp) {
                return None;
            }
            let active = self.key_pressed.take()?;
            self.apply_state_change(resources, &[Some(active)]);
            if self.focused == Some(active)
                && self
                    .resolved
                    .get(&active)
                    .is_some_and(|resolved| !resolved.disabled)
            {
                return Some(self.click_event_with(resources, active, Modifiers::default()));
            }
            return None;
        }
        if let Some(action) = self.node_binding(&input) {
            if !input.repeat {
                self.invoke_action_with(resources, &action, self.focused);
            }
            return None;
        }
        if let Some(action) = self.menu_shortcut(&input) {
            if !input.repeat {
                self.invoke_action_with(resources, &action, self.focused);
            }
            return None;
        }
        if let Some(action) = self.global_binding(&input) {
            if !input.repeat {
                self.invoke_action_with(resources, &action, self.focused);
            }
            return None;
        }
        if input.state == KeyState::Pressed
            && input.modifiers.alt
            && self.reorder_key_with(resources, &input)
        {
            return None;
        }
        if input.state == KeyState::Pressed
            && !input.repeat
            && input.modifiers.command()
            && !input.modifiers.alt
            && let Key::Character(text) = &input.key
            && text.chars().count() == 1
        {
            let shortcut = text
                .chars()
                .next()
                .expect("the character exists")
                .to_ascii_lowercase();
            let handled = match shortcut {
                'z' if input.modifiers.shift => self.redo_with(resources),
                'z' => self.undo_with(resources),
                'y' => self.redo_with(resources),
                _ => false,
            };
            if handled {
                return None;
            }
        }
        if let Some(event) = self.range_key_with(resources, &input) {
            return event;
        }
        if let Some(event) = self.table_cell_key_with(resources, &input) {
            return event;
        }
        if input.state == KeyState::Pressed && self.scroll_key_with(resources, &input) {
            return None;
        }
        if self.key_event_handler_with(&input, NodeEvent::KeyDown) {
            return None;
        }
        if input.repeat {
            return Some(UiEvent::UnhandledKey(input));
        }
        if let Some(event) = self.structural_key_with(resources, &input) {
            return event;
        }
        match (&input.key, input.state) {
            (Key::Named(NamedKey::Tab), KeyState::Pressed) => {
                let old = self.focused;
                let next = self.move_focus(resources, input.modifiers.shift);
                (next != old)
                    .then_some(UiEvent::FocusChanged(next))
                    .or(Some(UiEvent::UnhandledKey(input)))
            }
            (Key::Named(NamedKey::Escape), KeyState::Pressed) => {
                if self.dismiss_tooltip_with(resources) {
                    return None;
                }
                if self.dismiss_top_popover_with(resources) {
                    return None;
                }
                let Some(old) = self.focused.take() else {
                    return Some(UiEvent::UnhandledKey(input));
                };
                self.sync_temporal_focus(None);
                self.cancel_preedit_for(Some(old));
                self.focus_visible = false;
                self.focus_ring_dirty = true;
                self.apply_state_change(resources, &[Some(old)]);
                self.refresh_editor_scene(resources);
                Some(UiEvent::FocusChanged(None))
            }
            (
                Key::Named(
                    NamedKey::ArrowLeft
                    | NamedKey::ArrowRight
                    | NamedKey::ArrowUp
                    | NamedKey::ArrowDown,
                ),
                KeyState::Pressed,
            ) => {
                let Key::Named(key) = input.key else {
                    return Some(UiEvent::UnhandledKey(input));
                };
                let old = self.focused;
                let Some(next) = self.move_focus_direction(resources, key) else {
                    return Some(UiEvent::UnhandledKey(input));
                };
                (Some(next) != old)
                    .then_some(UiEvent::FocusChanged(Some(next)))
                    .or(Some(UiEvent::UnhandledKey(input)))
            }
            (Key::Named(NamedKey::Enter | NamedKey::Space), KeyState::Pressed) => {
                let Some(id) = self.focused else {
                    return Some(UiEvent::UnhandledKey(input));
                };
                if !self.is_actionable_node(id) {
                    return Some(UiEvent::UnhandledKey(input));
                }
                let resolved = self
                    .resolved
                    .get(&id)
                    .unwrap_or_else(|| panic!("node {id:?} is resolved"));
                if resolved.disabled {
                    return Some(UiEvent::UnhandledKey(input));
                }
                let old = self.key_pressed;
                self.key_pressed = Some(id);
                if old != Some(id) {
                    self.apply_state_change(resources, &[old, Some(id)]);
                }
                None
            }
            _ => Some(UiEvent::UnhandledKey(input)),
        }
    }

    fn key_editable(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        input: &KeyInput,
    ) -> EditableOutcome {
        if input.state == KeyState::Pressed
            && (self.touch_selection.is_some() || self.selection_handles.is_some())
        {
            self.clear_touch_selection(resources);
        }
        if self.is_rich_node(id) {
            return self.key_rich_editable(resources, id, input);
        }
        match &input.key {
            Key::Named(NamedKey::Tab) => {
                if self
                    .table_edit
                    .as_ref()
                    .is_some_and(|edit| edit.editor == id)
                {
                    self.end_table_edit_with(resources, true);
                }
                EditableOutcome::Unhandled
            }
            Key::Named(NamedKey::Escape) => {
                if self
                    .table_edit
                    .as_ref()
                    .is_some_and(|edit| edit.editor == id)
                {
                    let cell = self.end_table_edit_with(resources, true);
                    return EditableOutcome::Consumed(
                        cell.map(|cell| UiEvent::FocusChanged(Some(cell))),
                    );
                }
                let has_preedit = self
                    .editors
                    .get(&id)
                    .is_some_and(|editor| editor.has_preedit());
                if has_preedit {
                    self.cancel_preedit_for(Some(id));
                    self.refresh_editor_scene(resources);
                    return EditableOutcome::Consumed(None);
                }
                let has_selection = self
                    .editors
                    .get(&id)
                    .is_some_and(|editor| editor.has_selection());
                if has_selection {
                    if let Some(editor) = self.editors.get_mut(&id) {
                        editor.clear_selection(&mut resources.text);
                    }
                    self.refresh_editor_scene(resources);
                    return EditableOutcome::Consumed(None);
                }
                EditableOutcome::Unhandled
            }
            Key::Named(NamedKey::Enter) => {
                if !self.is_multiline_node(id) {
                    if self
                        .table_edit
                        .as_ref()
                        .is_some_and(|edit| edit.editor == id)
                    {
                        let cell = self.end_table_edit_with(resources, true);
                        return EditableOutcome::Consumed(
                            cell.map(|cell| UiEvent::FocusChanged(Some(cell))),
                        );
                    }
                    self.submit_form_with(resources, Some(id));
                    return EditableOutcome::Consumed(None);
                }
                self.cancel_preedit_for(Some(id));
                let changed = self
                    .editors
                    .get_mut(&id)
                    .is_some_and(|editor| editor.enter(&mut resources.text));
                self.finish_edit(resources, id, changed);
                EditableOutcome::Consumed(None)
            }
            Key::Named(NamedKey::Space) => {
                self.cancel_preedit_for(Some(id));
                let changed = self
                    .editors
                    .get_mut(&id)
                    .is_some_and(|editor| editor.insert(" "));
                self.finish_edit(resources, id, changed);
                EditableOutcome::Consumed(None)
            }
            Key::Named(NamedKey::Backspace) => {
                if input.modifiers.alt {
                    return EditableOutcome::Unhandled;
                }
                self.cancel_preedit_for(Some(id));
                let word = input.modifiers.command();
                let changed = self.editors.get_mut(&id).is_some_and(|editor| {
                    if word {
                        editor.delete_word_backward(&mut resources.text)
                    } else {
                        editor.backspace(&mut resources.text)
                    }
                });
                self.finish_edit(resources, id, changed);
                EditableOutcome::Consumed(None)
            }
            Key::Named(NamedKey::Delete) => {
                if input.modifiers.alt {
                    return EditableOutcome::Unhandled;
                }
                self.cancel_preedit_for(Some(id));
                let word = input.modifiers.command();
                let changed = self.editors.get_mut(&id).is_some_and(|editor| {
                    if word {
                        editor.delete_word_forward(&mut resources.text)
                    } else {
                        editor.delete(&mut resources.text)
                    }
                });
                self.finish_edit(resources, id, changed);
                EditableOutcome::Consumed(None)
            }
            Key::Named(
                NamedKey::Home
                | NamedKey::End
                | NamedKey::ArrowLeft
                | NamedKey::ArrowRight
                | NamedKey::ArrowUp
                | NamedKey::ArrowDown,
            ) => {
                if input.modifiers.alt {
                    return EditableOutcome::Unhandled;
                }
                self.cancel_preedit_for(Some(id));
                let command = input.modifiers.command();
                let motion = match input.key {
                    Key::Named(NamedKey::Home) if command => EditorMotion::BufferStart,
                    Key::Named(NamedKey::End) if command => EditorMotion::BufferEnd,
                    Key::Named(NamedKey::Home) => EditorMotion::Home,
                    Key::Named(NamedKey::End) => EditorMotion::End,
                    Key::Named(NamedKey::ArrowLeft) if command => EditorMotion::WordLeft,
                    Key::Named(NamedKey::ArrowRight) if command => EditorMotion::WordRight,
                    Key::Named(NamedKey::ArrowLeft) => EditorMotion::Left,
                    Key::Named(NamedKey::ArrowRight) => EditorMotion::Right,
                    Key::Named(NamedKey::ArrowUp) => EditorMotion::Up,
                    Key::Named(NamedKey::ArrowDown) => EditorMotion::Down,
                    _ => return EditableOutcome::Unhandled,
                };
                self.finish_edit_session();
                if let Some(editor) = self.editors.get_mut(&id) {
                    editor.move_cursor(&mut resources.text, motion, input.modifiers.shift);
                }
                self.refresh_editor_scene(resources);
                EditableOutcome::Consumed(None)
            }
            Key::Character(text) => {
                if input.modifiers.alt {
                    return EditableOutcome::Unhandled;
                }
                if input.modifiers.command() {
                    if text.chars().count() == 1 {
                        let shortcut = text
                            .chars()
                            .next()
                            .expect("the character exists")
                            .to_ascii_lowercase();
                        match shortcut {
                            'a' => {
                                if let Some(editor) = self.editors.get_mut(&id) {
                                    editor.select_all();
                                }
                                self.refresh_editor_scene(resources);
                                return EditableOutcome::Consumed(None);
                            }
                            'b' | 'i' | 'u' => {
                                if !self.document.node(id).role().is_password() {
                                    self.toggle_selection_style(resources, id, shortcut);
                                }
                                return EditableOutcome::Consumed(None);
                            }
                            'z' => {
                                if input.modifiers.shift {
                                    self.redo_with(resources);
                                } else {
                                    self.undo_with(resources);
                                }
                                return EditableOutcome::Consumed(None);
                            }
                            'y' => {
                                self.redo_with(resources);
                                return EditableOutcome::Consumed(None);
                            }
                            _ => {}
                        }
                    }
                    return EditableOutcome::Unhandled;
                }
                if self
                    .editors
                    .get(&id)
                    .is_some_and(|editor| editor.has_preedit())
                {
                    self.cancel_preedit_for(Some(id));
                }
                let text = if self.is_multiline_node(id) {
                    text.clone()
                } else {
                    sanitize_single_line(text)
                };
                let changed = self
                    .editors
                    .get_mut(&id)
                    .is_some_and(|editor| editor.insert(&text));
                self.finish_edit(resources, id, changed);
                EditableOutcome::Consumed(None)
            }
            _ => EditableOutcome::Unhandled,
        }
    }

    fn rich_delete_word(&mut self, resources: &mut UiResources, id: NodeId, forward: bool) {
        let had_selection = self
            .rich_editors
            .get(&id)
            .is_some_and(RichTextEditor::has_selection);
        let moved = if had_selection {
            false
        } else {
            self.rich_move_cursor(
                resources,
                id,
                if forward {
                    EditorMotion::WordRight
                } else {
                    EditorMotion::WordLeft
                },
                true,
            )
        };
        if !had_selection && !moved {
            return;
        }
        let changed = self.rich_editors.get_mut(&id).is_some_and(|editor| {
            if forward {
                editor.delete()
            } else {
                editor.backspace()
            }
        });
        if changed {
            self.finish_edit_session();
            self.commit_rich_editor_isolated(resources, id);
        }
    }

    fn key_rich_editable(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        input: &KeyInput,
    ) -> EditableOutcome {
        if input.state == KeyState::Pressed
            && (self.touch_selection.is_some() || self.selection_handles.is_some())
        {
            self.clear_touch_selection(resources);
        }
        match &input.key {
            Key::Named(NamedKey::Tab) => {
                if input.modifiers.alt || input.modifiers.super_key || input.modifiers.control {
                    return EditableOutcome::Unhandled;
                }
                let in_list = self
                    .rich_editors
                    .get(&id)
                    .is_some_and(RichTextEditor::in_list);
                if in_list {
                    let cancelled = self.cancel_preedit_for(Some(id));
                    let changed = if input.modifiers.shift {
                        self.rich_editors
                            .get_mut(&id)
                            .is_some_and(|editor| editor.outdent_list_item())
                    } else {
                        self.rich_editors
                            .get_mut(&id)
                            .is_some_and(|editor| editor.indent_list_item())
                    };
                    if changed {
                        self.finish_edit_session();
                        self.commit_rich_editor_isolated(resources, id);
                    } else if cancelled {
                        self.refresh_editor_scene(resources);
                    }
                    return EditableOutcome::Consumed(None);
                }
                let in_table = self
                    .rich_editors
                    .get(&id)
                    .is_some_and(RichTextEditor::in_table);
                if in_table {
                    let forward = !input.modifiers.shift;
                    if self.rich_apply_call(resources, id, |editor| editor.move_table_cell(forward))
                    {
                        return EditableOutcome::Consumed(None);
                    }
                }
                EditableOutcome::Unhandled
            }
            Key::Named(NamedKey::Escape) => {
                if self.cancel_preedit_for(Some(id)) {
                    self.refresh_editor_scene(resources);
                    return EditableOutcome::Consumed(None);
                }
                let cleared = self
                    .rich_editors
                    .get_mut(&id)
                    .is_some_and(|editor| editor.clear_selection());
                if cleared {
                    self.refresh_editor_scene(resources);
                    return EditableOutcome::Consumed(None);
                }
                EditableOutcome::Unhandled
            }
            Key::Named(NamedKey::Enter) => {
                self.cancel_preedit_for(Some(id));
                let changed = self
                    .rich_editors
                    .get_mut(&id)
                    .is_some_and(|editor| editor.enter());
                self.rich_edit_finished(resources, id, changed);
                EditableOutcome::Consumed(None)
            }
            Key::Named(NamedKey::Space) => {
                self.cancel_preedit_for(Some(id));
                let changed = self
                    .rich_editors
                    .get_mut(&id)
                    .is_some_and(|editor| editor.insert_text(" "));
                self.rich_edit_finished(resources, id, changed);
                EditableOutcome::Consumed(None)
            }
            Key::Named(NamedKey::Backspace) => {
                if input.modifiers.alt {
                    return EditableOutcome::Unhandled;
                }
                if input.modifiers.command() {
                    self.rich_delete_word(resources, id, false);
                    return EditableOutcome::Consumed(None);
                }
                self.cancel_preedit_for(Some(id));
                let changed = self
                    .rich_editors
                    .get_mut(&id)
                    .is_some_and(|editor| editor.backspace());
                self.rich_edit_finished(resources, id, changed);
                EditableOutcome::Consumed(None)
            }
            Key::Named(NamedKey::Delete) => {
                if input.modifiers.alt {
                    return EditableOutcome::Unhandled;
                }
                if input.modifiers.command() {
                    self.rich_delete_word(resources, id, true);
                    return EditableOutcome::Consumed(None);
                }
                self.cancel_preedit_for(Some(id));
                let changed = self
                    .rich_editors
                    .get_mut(&id)
                    .is_some_and(|editor| editor.delete());
                self.rich_edit_finished(resources, id, changed);
                EditableOutcome::Consumed(None)
            }
            Key::Named(
                NamedKey::Home
                | NamedKey::End
                | NamedKey::ArrowLeft
                | NamedKey::ArrowRight
                | NamedKey::ArrowUp
                | NamedKey::ArrowDown,
            ) => {
                if input.modifiers.alt {
                    return EditableOutcome::Unhandled;
                }
                let command = input.modifiers.command();
                let motion = match input.key {
                    Key::Named(NamedKey::Home) if command => EditorMotion::BufferStart,
                    Key::Named(NamedKey::End) if command => EditorMotion::BufferEnd,
                    Key::Named(NamedKey::Home) => EditorMotion::Home,
                    Key::Named(NamedKey::End) => EditorMotion::End,
                    Key::Named(NamedKey::ArrowLeft) if command => EditorMotion::WordLeft,
                    Key::Named(NamedKey::ArrowRight) if command => EditorMotion::WordRight,
                    Key::Named(NamedKey::ArrowLeft) => EditorMotion::Left,
                    Key::Named(NamedKey::ArrowRight) => EditorMotion::Right,
                    Key::Named(NamedKey::ArrowUp) => EditorMotion::Up,
                    Key::Named(NamedKey::ArrowDown) => EditorMotion::Down,
                    _ => return EditableOutcome::Unhandled,
                };
                self.finish_edit_session();
                self.rich_move_cursor(resources, id, motion, input.modifiers.shift);
                EditableOutcome::Consumed(None)
            }
            Key::Character(text) => {
                if input.modifiers.alt {
                    return EditableOutcome::Unhandled;
                }
                if input.modifiers.command() {
                    if text.chars().count() == 1 {
                        let shortcut = text
                            .chars()
                            .next()
                            .expect("the character exists")
                            .to_ascii_lowercase();
                        match shortcut {
                            'a' => {
                                self.rich_select_all(resources, id);
                                return EditableOutcome::Consumed(None);
                            }
                            'b' | 'i' | 'u' => {
                                self.rich_toggle_style(resources, id, shortcut);
                                return EditableOutcome::Consumed(None);
                            }
                            'z' => {
                                if input.modifiers.shift {
                                    self.redo_with(resources);
                                } else {
                                    self.undo_with(resources);
                                }
                                return EditableOutcome::Consumed(None);
                            }
                            'y' => {
                                self.redo_with(resources);
                                return EditableOutcome::Consumed(None);
                            }
                            _ => {}
                        }
                    }
                    return EditableOutcome::Unhandled;
                }
                self.cancel_preedit_for(Some(id));
                let changed = self
                    .rich_editors
                    .get_mut(&id)
                    .is_some_and(|editor| editor.insert_text(text));
                self.rich_edit_finished(resources, id, changed);
                EditableOutcome::Consumed(None)
            }
            _ => EditableOutcome::Unhandled,
        }
    }
}
