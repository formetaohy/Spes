use super::{Ui, UiEvent, UiResources};
use crate::{RichNavigation, SemanticAction};
use spes_data::{RichDocument, TextAlign, style_decoration, style_is_italic, style_weight};
use spes_document::{NodeId, TextDecoration, TextStylePatch, UnderlineStyle};
use spes_geometry::Point;
use spes_text::{
    EditorMotion, RichBlockKind, RichDocumentLayout, RichDocumentPos, RichOutlineKind,
    RichOutlineNode, RichTextEditor,
};
use spes_transfer::TransferData;

#[derive(Clone, Debug, PartialEq)]
pub enum RichCommand {
    SetBlock(RichBlockKind),
    SetAlignment(Option<TextAlign>),
    SetLink(Option<String>),
    ClearFormatting,
    IndentList,
    OutdentList,
    InsertTable { rows: usize, columns: usize },
    InsertTableRowAbove,
    InsertTableRowBelow,
    InsertTableColumnBefore,
    InsertTableColumnAfter,
    RemoveTableRow,
    RemoveTableColumn,
    ToggleTableHeaderRow,
    SetTableColumnAlignment(Option<TextAlign>),
    Undo,
    Redo,
    SelectAll,
}

pub(crate) fn rich_layout(
    resources: &mut UiResources,
    document: &RichDocument,
    style: &spes_document::Style,
    width: f32,
    scheme: spes_document::ColorScheme,
) -> RichDocumentLayout {
    let base = spes_layout::text_format(&style.text);
    spes_text::layout_rich_document_with_scheme(&mut resources.text, document, &base, width, scheme)
}

impl Ui {
    pub(crate) fn is_rich_node(&self, id: NodeId) -> bool {
        self.resolved
            .get(&id)
            .is_some_and(|resolved| resolved.document.is_some())
    }

    pub(crate) fn sync_rich_editor(&mut self, id: NodeId, document: &RichDocument, external: bool) {
        if let Some(editor) = self.rich_editors.get_mut(&id) {
            if editor.has_preedit() {
                if !external {
                    return;
                }
                editor.cancel_preedit();
            }
            if external || editor.document() != document {
                editor.set_document(document.clone());
            }
            return;
        }
        self.rich_editors
            .insert(id, RichTextEditor::new(document.clone()));
    }

    pub(crate) fn commit_rich_editor(&mut self, resources: &mut UiResources, id: NodeId) {
        self.commit_rich_editor_with(resources, id, true);
    }

    pub(crate) fn commit_rich_editor_isolated(&mut self, resources: &mut UiResources, id: NodeId) {
        self.commit_rich_editor_with(resources, id, false);
    }

    fn commit_rich_editor_with(&mut self, resources: &mut UiResources, id: NodeId, coalesce: bool) {
        let Some(document) = self
            .rich_editors
            .get(&id)
            .map(|editor| editor.document().clone())
        else {
            return;
        };
        let node = self.document.node(id);
        let binding = node
            .text()
            .and_then(|template| template.single_binding())
            .expect("a rich text input binds a single data path");
        let path = spes_data::resolve_path(binding, node.scope());
        if coalesce {
            let key = self.edit_history_key(id);
            self.store
                .begin_coalesced_transaction("Edit rich text", key);
        } else {
            self.finish_edit_session();
            self.store.begin_transaction("Edit rich text");
        }
        let changed = self
            .store
            .set_exact(&path, spes_data::Value::RichDocument(document.clone()));
        self.store.commit_transaction();
        if changed {
            self.events.push(UiEvent::TextChanged {
                node: id,
                text: document.plain_text(),
            });
        }
        self.update_with(resources);
        if changed {
            self.invoke_change_action_with(resources, id);
        }
        self.refresh_editor_scene(resources);
    }

    pub(crate) fn rich_editor_layout(
        &self,
        resources: &mut UiResources,
        id: NodeId,
        editor: &RichTextEditor,
    ) -> Option<RichDocumentLayout> {
        let resolved = self.resolved.get(&id)?;
        let (_, width) = self.text_input_geometry(id)?;
        Some(rich_layout(
            resources,
            editor.document(),
            &resolved.style,
            width,
            self.color_scheme,
        ))
    }

    pub(crate) fn rich_editor_click(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        point: Point,
        click_count: u8,
    ) {
        if self.cancel_preedit_for(Some(id)) {
            self.refresh_editor_scene(resources);
        }
        let Some(document) = self
            .resolved
            .get(&id)
            .and_then(|resolved| resolved.document.clone())
        else {
            return;
        };
        self.rich_editors
            .entry(id)
            .or_insert_with(|| RichTextEditor::new(document));
        let Some(layout) = (|| {
            let editor = self.rich_editors.get(&id)?;
            self.rich_editor_layout(resources, id, editor)
        })() else {
            return;
        };
        let local = self.layout.transform(id).inverse().apply(point);
        let Some((hit, _)) = self.editor_viewport_clamped_y(id, local) else {
            return;
        };
        let previous = self
            .rich_editors
            .get(&id)
            .expect("the rich editor exists")
            .document()
            .clone();
        let changed = {
            let editor = self
                .rich_editors
                .get_mut(&id)
                .expect("the rich editor exists");
            match click_count {
                2 => editor.select_word_at(&mut resources.text, &layout, hit.x, hit.y),
                3 => editor.select_line_at(&mut resources.text, &layout, hit.x, hit.y),
                _ => editor.click(&mut resources.text, &layout, hit.x, hit.y),
            }
        };
        let document_changed = self
            .rich_editors
            .get(&id)
            .expect("the rich editor exists")
            .document()
            != &previous;
        if document_changed {
            self.commit_rich_editor_isolated(resources, id);
        } else if changed {
            self.refresh_editor_scene(resources);
        }
    }

    pub(crate) fn rich_editor_drag(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        point: Point,
    ) {
        if self.cancel_preedit_for(Some(id)) {
            self.refresh_editor_scene(resources);
        }
        if !self.rich_editors.contains_key(&id) {
            return;
        }
        let local = self.layout.transform(id).inverse().apply(point);
        let Some((hit, _)) = self.editor_viewport_clamped_y(id, local) else {
            return;
        };
        let Some(layout) = (|| {
            let editor = self.rich_editors.get(&id)?;
            self.rich_editor_layout(resources, id, editor)
        })() else {
            return;
        };
        let changed = self
            .rich_editors
            .get_mut(&id)
            .expect("the rich editor exists")
            .drag(&mut resources.text, &layout, hit.x, hit.y);
        if changed {
            self.refresh_editor_scene(resources);
        }
    }

    pub(crate) fn rich_edit_finished(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        changed: bool,
    ) {
        if changed {
            self.commit_rich_editor(resources, id);
        } else {
            self.refresh_editor_scene(resources);
        }
    }

    pub(crate) fn rich_apply_call<F>(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        f: F,
    ) -> bool
    where
        F: FnOnce(&mut RichTextEditor) -> bool,
    {
        self.finish_edit_session();
        if self.cancel_preedit_for(Some(id)) {
            self.refresh_editor_scene(resources);
        }
        let Some(editor) = self.rich_editors.get_mut(&id) else {
            return false;
        };
        let before_revision = editor.revision();
        let before_document = editor.document().clone();
        let _changed = f(editor);
        let document_changed = editor.document() != &before_document;
        let selection_changed = editor.revision() != before_revision;
        if document_changed {
            self.commit_rich_editor_isolated(resources, id);
        } else if selection_changed {
            self.refresh_editor_scene(resources);
        }
        document_changed || selection_changed
    }

    pub(crate) fn rich_apply_patch(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        patch: &TextStylePatch,
    ) -> bool {
        let properties = spes_document::text_style_patch_to_properties(patch);
        self.rich_apply_call(resources, id, move |editor| editor.apply_style(&properties))
    }

    pub(crate) fn rich_toggle_style(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        shortcut: char,
    ) -> bool {
        let Some(style) = self
            .rich_editors
            .get(&id)
            .and_then(RichTextEditor::inline_style_at_cursor)
        else {
            return false;
        };
        let patch = match shortcut {
            'b' => TextStylePatch {
                weight: Some(if style_weight(&style).unwrap_or(400) >= 700 {
                    400
                } else {
                    700
                }),
                ..TextStylePatch::default()
            },
            'i' => TextStylePatch {
                style: Some(if style_is_italic(&style) {
                    spes_document::FontStyle::Normal
                } else {
                    spes_document::FontStyle::Italic
                }),
                ..TextStylePatch::default()
            },
            'u' => {
                let (underlined, strikethrough, overline) = style_decoration(&style);
                TextStylePatch {
                    decoration: Some(TextDecoration {
                        underline: if underlined {
                            UnderlineStyle::None
                        } else {
                            UnderlineStyle::Single
                        },
                        strikethrough,
                        overline,
                    }),
                    ..TextStylePatch::default()
                }
            }
            's' => {
                let (underlined, strikethrough, overline) = style_decoration(&style);
                TextStylePatch {
                    decoration: Some(TextDecoration {
                        underline: if underlined {
                            UnderlineStyle::Single
                        } else {
                            UnderlineStyle::None
                        },
                        strikethrough: !strikethrough,
                        overline,
                    }),
                    ..TextStylePatch::default()
                }
            }
            _ => return false,
        };
        self.rich_apply_patch(resources, id, &patch)
    }

    pub fn rich_command(&mut self, node: NodeId, command: RichCommand) -> bool {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            ui.rich_command_with(resources, node, command)
        })
    }

    pub(crate) fn rich_command_with(
        &mut self,
        resources: &mut UiResources,
        node: NodeId,
        command: RichCommand,
    ) -> bool {
        if !self.document.contains(node)
            || !self.is_editable_enabled(node)
            || !self.is_rich_node(node)
        {
            return false;
        }
        match command {
            RichCommand::Undo => return self.undo_with(resources),
            RichCommand::Redo => return self.redo_with(resources),
            _ => {}
        }
        self.rich_apply_call(resources, node, |editor| match command {
            RichCommand::SetBlock(kind) => editor.set_block_kind(kind),
            RichCommand::SetAlignment(align) => editor.set_alignment(align),
            RichCommand::SetLink(link) => editor.set_link(link.as_deref()),
            RichCommand::ClearFormatting => {
                const KEYS: &[&str] = &[
                    "color",
                    "background_color",
                    "font_family",
                    "font_size",
                    "line_height",
                    "font_weight",
                    "font_style",
                    "font_stretch",
                    "font_features",
                    "font_variations",
                    "letter_spacing",
                    "word_spacing",
                    "text_decoration",
                    "text_decoration_color",
                    "underline",
                    "strikethrough",
                    "overline",
                    "link",
                ];
                let mut changed = false;
                for key in KEYS {
                    changed |= editor.remove_style_key(key);
                }
                changed
            }
            RichCommand::IndentList => editor.indent_list_item(),
            RichCommand::OutdentList => editor.outdent_list_item(),
            RichCommand::InsertTable { rows, columns } => editor.insert_table(rows, columns),
            RichCommand::InsertTableRowAbove => editor.insert_table_row_above(),
            RichCommand::InsertTableRowBelow => editor.insert_table_row_below(),
            RichCommand::InsertTableColumnBefore => editor.insert_table_column_before(),
            RichCommand::InsertTableColumnAfter => editor.insert_table_column_after(),
            RichCommand::RemoveTableRow => editor.remove_table_row(),
            RichCommand::RemoveTableColumn => editor.remove_table_column(),
            RichCommand::ToggleTableHeaderRow => editor.toggle_table_header_row(),
            RichCommand::SetTableColumnAlignment(align) => editor.set_table_column_alignment(align),
            RichCommand::Undo | RichCommand::Redo => {
                unreachable!("undo and redo route through unified history")
            }
            RichCommand::SelectAll => editor.select_all(),
        })
    }

    pub(crate) fn rich_copy_selection(&self) -> Option<String> {
        let id = self.focused?;
        let editor = self.rich_editors.get(&id)?;
        if editor.has_preedit() {
            return None;
        }
        editor.selected_text()
    }

    pub(crate) fn rich_cut_selection_with(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
    ) -> Option<String> {
        if !self.is_editable_enabled(id) || !self.rich_editors.contains_key(&id) {
            return None;
        }
        let cancelled = self.cancel_preedit_for(Some(id));
        let text = self.rich_editors.get_mut(&id)?.cut_selection();
        match text {
            Some(text) => {
                self.commit_rich_editor_isolated(resources, id);
                Some(text)
            }
            None => {
                if cancelled {
                    self.refresh_editor_scene(resources);
                }
                None
            }
        }
    }

    pub(crate) fn rich_selection_transfer(&self) -> Option<TransferData> {
        let id = self.focused?;
        let document = self.rich_editors.get(&id)?.selected_document()?;
        Some(TransferData::from_document(&document))
    }

    pub(crate) fn rich_paste_transfer(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        plain: &str,
        data: &TransferData,
    ) -> bool {
        self.cancel_preedit_for(Some(id));
        self.finish_edit_session();
        let Some(source) = data.document() else {
            self.refresh_editor_scene(resources);
            return false;
        };
        let changed = self.rich_editors.get_mut(&id).is_some_and(|editor| {
            if source.is_empty() {
                editor.paste_text(plain)
            } else {
                editor.paste_document(&source)
            }
        });
        if changed {
            self.commit_rich_editor_isolated(resources, id);
        } else {
            self.refresh_editor_scene(resources);
        }
        changed
    }

    pub(crate) fn rich_paste_text(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        text: &str,
    ) -> bool {
        self.cancel_preedit_for(Some(id));
        self.finish_edit_session();
        let changed = self
            .rich_editors
            .get_mut(&id)
            .is_some_and(|editor| editor.paste_text(text));
        if changed {
            self.commit_rich_editor_isolated(resources, id);
        } else {
            self.refresh_editor_scene(resources);
        }
        changed
    }

    pub(crate) fn rich_select_all(&mut self, resources: &mut UiResources, id: NodeId) -> bool {
        self.cancel_preedit_for(Some(id));
        let Some(editor) = self.rich_editors.get_mut(&id) else {
            return false;
        };
        editor.select_all();
        self.refresh_editor_scene(resources);
        true
    }

    pub(crate) fn rich_move_cursor(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        motion: EditorMotion,
        extend: bool,
    ) -> bool {
        self.finish_edit_session();
        let cancelled = self.cancel_preedit_for(Some(id));
        let Some(layout) = (|| {
            let editor = self.rich_editors.get(&id)?;
            self.rich_editor_layout(resources, id, editor)
        })() else {
            if cancelled {
                self.refresh_editor_scene(resources);
            }
            return cancelled;
        };
        let Some(editor) = self.rich_editors.get_mut(&id) else {
            return cancelled;
        };
        let changed = editor.move_cursor(&mut resources.text, &layout, motion, extend);
        if changed || cancelled {
            self.refresh_editor_scene(resources);
        }
        changed || cancelled
    }

    pub(crate) fn rich_insert_ime(&mut self, resources: &mut UiResources, id: NodeId, text: &str) {
        let changed = self
            .rich_editors
            .get_mut(&id)
            .is_some_and(|editor| editor.insert_text(text));
        self.rich_edit_finished(resources, id, changed);
    }

    pub(crate) fn rich_set_value(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        text: &str,
    ) -> bool {
        self.cancel_preedit_for(Some(id));
        self.finish_edit_session();
        let document = document_from_plain(text);
        let Some(editor) = self.rich_editors.get_mut(&id) else {
            return false;
        };
        editor.set_document(document);
        self.commit_rich_editor_isolated(resources, id);
        true
    }

    pub(crate) fn rich_editor_value(&self, id: NodeId) -> Option<String> {
        self.rich_editors
            .get(&id)
            .map(|editor| editor.document().plain_text())
    }

    pub(crate) fn rich_replace_selected_text(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        text: &str,
    ) -> Option<String> {
        self.cancel_preedit_for(Some(id));
        let changed = self
            .rich_editors
            .get_mut(&id)
            .is_some_and(|editor| editor.insert_text(text));
        if changed {
            self.commit_rich_editor_isolated(resources, id);
        }
        self.rich_editor_value(id)
    }

    pub(crate) fn rich_set_text_selection(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        anchor: usize,
        focus: usize,
    ) {
        self.cancel_preedit_for(Some(id));
        let Some(editor) = self.rich_editors.get_mut(&id) else {
            return;
        };
        editor.set_selection_offsets(anchor, focus);
        self.refresh_editor_scene(resources);
    }

    fn rich_display_layout(
        &self,
        resources: &mut UiResources,
        id: NodeId,
    ) -> Option<RichDocumentLayout> {
        let resolved = self.resolved.get(&id)?;
        let document = self
            .rich_editors
            .get(&id)
            .map(RichTextEditor::document)
            .or(resolved.document.as_ref())?;
        let (_, width) = self.text_input_geometry(id)?;
        Some(rich_layout(
            resources,
            document,
            &resolved.style,
            width,
            self.color_scheme,
        ))
    }

    pub(crate) fn rich_semantic_action(
        &mut self,
        resources: &mut UiResources,
        editor: NodeId,
        key: u64,
        action: SemanticAction,
    ) -> Option<UiEvent> {
        self.update_with(resources);
        if !self.document.contains(editor)
            || !self.is_editable_enabled(editor)
            || !self.is_rich_node(editor)
            || self.is_modal_background(editor)
        {
            return None;
        }
        let layout = self.rich_display_layout(resources, editor)?;
        let outline = layout.outline.iter().find(|node| node.key == key)?;
        let (target, link) = match &outline.kind {
            RichOutlineKind::Link {
                target,
                leaf,
                range,
            } => (
                RichDocumentPos {
                    leaf: *leaf,
                    byte: range.start,
                },
                Some(target.clone()),
            ),
            _ => {
                if outline.leaves.is_empty() {
                    return None;
                }
                (
                    RichDocumentPos {
                        leaf: outline.leaves.start,
                        byte: 0,
                    },
                    None,
                )
            }
        };
        match action {
            SemanticAction::Focus => {}
            SemanticAction::Click => {
                link.as_ref()?;
            }
            _ => return None,
        }
        let mut focused_changed = false;
        if self.is_focusable_node(editor) && self.focused != Some(editor) {
            self.set_focus_with(resources, Some(editor));
            focused_changed = true;
        }
        self.cancel_preedit_for(Some(editor));
        if !self.rich_editors.contains_key(&editor) {
            let document = self.resolved.get(&editor)?.document.clone()?;
            self.rich_editors
                .insert(editor, RichTextEditor::new(document));
        }
        let selection_changed = self
            .rich_editors
            .get_mut(&editor)?
            .set_selection(target, target);
        if selection_changed || focused_changed {
            self.refresh_editor_scene(resources);
        }
        match action {
            SemanticAction::Click => link.map(|target| UiEvent::LinkActivated {
                node: editor,
                target,
            }),
            SemanticAction::Focus => Some(UiEvent::FocusChanged(Some(editor))),
            _ => None,
        }
    }

    pub(crate) fn rich_navigate(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        navigation: RichNavigation,
    ) -> bool {
        self.update_with(resources);
        if !self.document.contains(id) || !self.is_editable_enabled(id) || !self.is_rich_node(id) {
            return false;
        }
        let Some(layout) = self.rich_display_layout(resources, id) else {
            return false;
        };
        if !self.rich_editors.contains_key(&id) {
            let Some(document) = self.resolved.get(&id).and_then(|r| r.document.clone()) else {
                return false;
            };
            self.rich_editors.insert(id, RichTextEditor::new(document));
        }
        let current = self
            .rich_editors
            .get(&id)
            .expect("the rich editor exists")
            .focus();
        let forward = navigation_forward(navigation);
        let current_key = (current.leaf, current.byte);
        let mut best: Option<((usize, usize), RichDocumentPos)> = None;
        for outline in &layout.outline {
            if !navigation_matches(&outline.kind, navigation) {
                continue;
            }
            if outline_contains(outline, current) {
                continue;
            }
            let Some((position_key, target)) = outline_position(outline) else {
                continue;
            };
            if forward && position_key <= current_key {
                continue;
            }
            if !forward && position_key >= current_key {
                continue;
            }
            let better = match best {
                None => true,
                Some((best_key, _)) => {
                    if forward {
                        position_key < best_key
                    } else {
                        position_key > best_key
                    }
                }
            };
            if better {
                best = Some((position_key, target));
            }
        }
        let Some((_, target)) = best else {
            return false;
        };
        let mut focused_changed = false;
        if self.is_focusable_node(id) && self.focused != Some(id) {
            self.set_focus_with(resources, Some(id));
            focused_changed = true;
        }
        self.cancel_preedit_for(Some(id));
        let changed = self
            .rich_editors
            .get_mut(&id)
            .is_some_and(|editor| editor.set_selection(target, target));
        if changed || focused_changed {
            self.refresh_editor_scene(resources);
        }
        true
    }
}

fn navigation_forward(navigation: RichNavigation) -> bool {
    matches!(
        navigation,
        RichNavigation::NextHeading
            | RichNavigation::NextList
            | RichNavigation::NextTable
            | RichNavigation::NextLink
    )
}

fn navigation_matches(kind: &RichOutlineKind, navigation: RichNavigation) -> bool {
    match navigation {
        RichNavigation::NextHeading | RichNavigation::PreviousHeading => {
            matches!(kind, RichOutlineKind::Heading(_))
        }
        RichNavigation::NextList | RichNavigation::PreviousList => {
            matches!(kind, RichOutlineKind::List { .. })
        }
        RichNavigation::NextTable | RichNavigation::PreviousTable => {
            matches!(kind, RichOutlineKind::Table)
        }
        RichNavigation::NextLink | RichNavigation::PreviousLink => {
            matches!(kind, RichOutlineKind::Link { .. })
        }
    }
}

fn outline_contains(outline: &RichOutlineNode, position: RichDocumentPos) -> bool {
    match &outline.kind {
        RichOutlineKind::Link { leaf, range, .. } => {
            *leaf == position.leaf && range.start <= position.byte && position.byte <= range.end
        }
        _ => !outline.leaves.is_empty() && outline.leaves.contains(&position.leaf),
    }
}

fn outline_position(outline: &RichOutlineNode) -> Option<((usize, usize), RichDocumentPos)> {
    match &outline.kind {
        RichOutlineKind::Link { leaf, range, .. } => Some((
            (*leaf, range.start),
            RichDocumentPos {
                leaf: *leaf,
                byte: range.start,
            },
        )),
        _ => {
            if outline.leaves.is_empty() {
                None
            } else {
                let leaf = outline.leaves.start;
                Some(((leaf, 0), RichDocumentPos { leaf, byte: 0 }))
            }
        }
    }
}

fn document_from_plain(text: &str) -> RichDocument {
    let blocks = text
        .split('\n')
        .map(spes_data::RichBlock::paragraph)
        .collect();
    RichDocument::new(blocks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Key, KeyInput, KeyState, Modifiers, NamedKey, RichNavigation, SemanticAction, SemanticId,
        Ui, UiEvent,
    };
    use spes_data::{Path, RichBlock, Value};
    use spes_geometry::Size;
    use spes_transfer::TransferFormat;

    const RICH_DOCUMENT: &str = r##"
        [data.note]
        blocks = [
            { kind = "heading", level = 1, runs = [{ text = "Title" }] },
            { kind = "paragraph", align = "center", runs = [
                { text = "Hello ", font_weight = 700, color = "#ff0000" },
                { text = "world" },
            ] },
            { kind = "list", ordered = true, items = [
                { blocks = [{ kind = "paragraph", runs = [{ text = "one" }] }] },
            ] },
            { kind = "table", alignments = ["left", "right"], rows = [
                { cells = [
                    { header = true, blocks = [{ kind = "paragraph", runs = [{ text = "A" }] }] },
                    { blocks = [{ kind = "paragraph", runs = [{ text = "B" }] }] },
                ] },
            ] },
            { kind = "code", language = "rust", text = "let x = 1;" },
            { kind = "quote", blocks = [{ kind = "paragraph", runs = [{ text = "quoted" }] }] },
        ]

        [ui]
        width = 360
        height = 320
        direction = "column"
        background = "#101010"

        [[ui.children]]
        name = "editor"
        role = "multiline_text_input"
        text = "{note}"
        width = 320
        background = "#000000"
    "##;

    fn rich_data(ui: &Ui) -> RichDocument {
        ui.store()
            .expect(&Path::parse("note"))
            .as_document()
            .clone()
    }

    fn ctrl(character: &str) -> KeyInput {
        KeyInput::new(Key::Character(character.into()), KeyState::Pressed).with_modifiers(
            Modifiers {
                control: true,
                ..Modifiers::default()
            },
        )
    }

    #[test]
    fn rich_document_renders_lays_out_and_edits_from_the_store_binding() {
        let mut ui = Ui::from_toml(RICH_DOCUMENT, Size::new(360.0, 320.0));
        let editor = ui.document().find("editor").unwrap();
        let resolved = ui.resolved(editor).unwrap();
        let document = resolved.document.clone().expect("bound rich document");
        assert_eq!(document.blocks.len(), 6);
        assert!(resolved.text.as_deref().unwrap().contains("Hello world"));
        let rect = *ui.rect(editor).unwrap();
        assert!(rect.size.height > 120.0, "auto height {}", rect.size.height);
        assert!(
            ui.scene()
                .instances()
                .iter()
                .any(|instance| instance.kind == spes_paint::KIND_GLYPH)
        );
        assert!(
            ui.scene()
                .instances()
                .iter()
                .any(|instance| instance.kind == spes_paint::KIND_GLYPH
                    && instance.color[0] > 0.9
                    && instance.color[1] < 0.2)
        );
        ui.set_focus(Some(editor));
        assert!(ui.wants_ime());
        assert!(ui.select_all());
        let typed = KeyInput::new(Key::Character("Hi".into()), KeyState::Pressed);
        assert_eq!(ui.key(typed), None);
        assert_eq!(rich_data(&ui).plain_text(), "Hi");
        assert!(ui.take_events().iter().any(|event| matches!(
            event,
            UiEvent::TextChanged { node, text } if *node == editor && text == "Hi"
        )));
        assert!(ui.undo());
        assert_eq!(rich_data(&ui).plain_text(), document.plain_text());
        assert!(ui.redo());
        assert_eq!(rich_data(&ui).plain_text(), "Hi");
        let enter = KeyInput::new(Key::Named(NamedKey::Enter), KeyState::Pressed);
        assert_eq!(ui.key(enter), None);
        let typed = KeyInput::new(Key::Character("next".into()), KeyState::Pressed);
        ui.key(typed);
        assert_eq!(rich_data(&ui).plain_text(), "Hi\nnext");
        assert!(ui.key(ctrl("z")).is_none());
        assert_eq!(rich_data(&ui).plain_text(), "Hi");
    }

    #[test]
    fn rich_selection_styles_links_commands_and_semantics_route_through_editor() {
        let mut ui = Ui::from_toml(RICH_DOCUMENT, Size::new(360.0, 320.0));
        let editor = ui.document().find("editor").unwrap();
        ui.set_focus(Some(editor));
        assert!(ui.select_all());
        assert!(ui.style_selection(spes_document::TextStylePatch {
            color: Some(spes_color::Color::from_hex("#00ff00")),
            weight: Some(700),
            ..spes_document::TextStylePatch::default()
        }));
        let document = rich_data(&ui);
        let first_leaf = match &document.blocks[0] {
            RichBlock::Heading { paragraph, .. } => paragraph.runs[0].style.clone(),
            other => panic!("heading at block zero: {other:?}"),
        };
        assert_eq!(first_leaf.get("font_weight"), Some(&Value::Int(700)));
        assert_eq!(
            first_leaf.get("color"),
            Some(&Value::Text("#00ff00ff".to_string()))
        );
        assert!(ui.rich_command(
            editor,
            RichCommand::SetLink(Some("https://spes.dev".into()))
        ));
        let document = rich_data(&ui);
        let RichBlock::Heading { paragraph, .. } = &document.blocks[0] else {
            panic!("heading remains");
        };
        assert_eq!(
            paragraph.runs[0].style.get("link"),
            Some(&Value::Text("https://spes.dev".to_string()))
        );
        assert!(ui.select_all());
        let html = ui
            .selection_transfer()
            .expect("selection transfer")
            .html()
            .unwrap();
        assert!(html.contains("href"), "{html}");
        assert!(ui.rich_command(editor, RichCommand::SetLink(None)));
        assert!(ui.rich_command(
            editor,
            RichCommand::SetAlignment(Some(spes_data::TextAlign::Right))
        ));
        let document = rich_data(&ui);
        let RichBlock::Heading { paragraph, .. } = &document.blocks[0] else {
            panic!("heading remains");
        };
        assert_eq!(paragraph.align, Some(spes_data::TextAlign::Right));
        assert_eq!(
            ui.semantic_action(
                editor,
                SemanticAction::SetTextSelection {
                    anchor: 0,
                    focus: 0
                }
            ),
            None
        );
        assert!(ui.rich_command(
            editor,
            RichCommand::SetBlock(spes_text::RichBlockKind::Heading(2))
        ));
        assert!(matches!(
            rich_data(&ui).blocks[0],
            RichBlock::Heading { level: 2, .. }
        ));
        assert!(ui.rich_command(
            editor,
            RichCommand::SetBlock(spes_text::RichBlockKind::Code)
        ));
        assert!(matches!(
            rich_data(&ui).blocks[0],
            RichBlock::CodeBlock { .. }
        ));
        assert!(ui.rich_command(
            editor,
            RichCommand::SetBlock(spes_text::RichBlockKind::Paragraph)
        ));
        assert!(matches!(rich_data(&ui).blocks[0], RichBlock::Paragraph(_)));
        assert!(ui.rich_command(editor, RichCommand::SelectAll));
        let semantics = ui.semantics();
        let node = semantics
            .nodes
            .iter()
            .find(|node| node.id == editor)
            .unwrap();
        assert!(node.editable);
        assert!(node.value.as_deref().unwrap().contains("Hello world"));
        assert!(node.text_selection.is_some());
        assert_eq!(
            ui.semantic_action(editor, SemanticAction::SetValue("Plain".into())),
            Some(UiEvent::TextChanged {
                node: editor,
                text: "Plain".into()
            })
        );
        assert_eq!(rich_data(&ui).plain_text(), "Plain");
        assert_eq!(
            ui.semantic_action(
                editor,
                SemanticAction::SetTextSelection {
                    anchor: 0,
                    focus: 2
                }
            ),
            None
        );
        assert_eq!(
            ui.semantic_action(editor, SemanticAction::ReplaceSelectedText("X".into())),
            Some(UiEvent::TextChanged {
                node: editor,
                text: "Xain".into()
            })
        );
        assert_eq!(rich_data(&ui).plain_text(), "Xain");
        assert!(ui.select_all());
        let bold = KeyInput::new(Key::Character("b".into()), KeyState::Pressed).with_modifiers(
            Modifiers {
                control: true,
                ..Modifiers::default()
            },
        );
        assert_eq!(ui.key(bold), None);
        let document = rich_data(&ui);
        let RichBlock::Paragraph(paragraph) = &document.blocks[0] else {
            panic!("paragraph exists");
        };
        assert_eq!(
            paragraph.runs[0].style.get("font_weight"),
            Some(&Value::Int(700))
        );
    }

    #[test]
    fn rich_clipboard_round_trips_structure_and_pastes_rich_formats() {
        let mut ui = Ui::from_toml(RICH_DOCUMENT, Size::new(360.0, 320.0));
        let editor = ui.document().find("editor").unwrap();
        ui.set_focus(Some(editor));
        assert!(ui.select_all());
        let original = rich_data(&ui);
        let transfer = ui.selection_transfer().expect("rich transfer");
        assert_eq!(
            transfer.select([TransferFormat::Html, TransferFormat::Text]),
            Some(TransferFormat::Html)
        );
        assert!(transfer.raw_rtf().is_some());
        assert!(transfer.raw_markdown().is_some());
        let typed = KeyInput::new(Key::Character("tmp".into()), KeyState::Pressed);
        ui.key(typed);
        assert_eq!(rich_data(&ui).plain_text(), "tmp");
        assert!(ui.select_all());
        assert_eq!(ui.paste_transfer(&transfer), Ok(true));
        let pasted = rich_data(&ui);
        assert_eq!(pasted.plain_text(), original.plain_text());
        assert_eq!(pasted.blocks.len(), original.blocks.len());
        assert!(matches!(
            pasted.blocks[0],
            RichBlock::Heading { level: 1, .. }
        ));
        assert!(matches!(pasted.blocks[1], RichBlock::Paragraph(_)));
        assert!(matches!(pasted.blocks[2], RichBlock::List(_)));
        assert!(matches!(pasted.blocks[3], RichBlock::Table(_)));
        assert!(matches!(pasted.blocks[4], RichBlock::CodeBlock { .. }));
        assert!(matches!(pasted.blocks[5], RichBlock::BlockQuote(_)));
        assert!(ui.select_all());
        let html = TransferData::from_html(
            "<h2>Heading</h2><ul><li>item</li></ul><p><strong>bold</strong></p>",
            None,
        );
        assert_eq!(ui.paste_transfer(&html), Ok(true));
        let document = rich_data(&ui);
        assert!(matches!(
            document.blocks[0],
            RichBlock::Heading { level: 2, .. }
        ));
        assert!(matches!(document.blocks[1], RichBlock::List(_)));
        assert!(document.plain_text().contains("bold"));
        assert!(ui.select_all());
        let markdown = TransferData::from_markdown("# One\n\nTwo", None);
        assert_eq!(ui.paste_transfer(&markdown), Ok(true));
        let document = rich_data(&ui);
        assert!(matches!(
            document.blocks[0],
            RichBlock::Heading { level: 1, .. }
        ));
        assert_eq!(document.plain_text(), "One\nTwo");
    }

    #[test]
    fn rich_table_commands_and_pointer_editing_work_end_to_end() {
        let source = r##"
            [data.note]
            blocks = [
                { kind = "paragraph", runs = [{ text = "" }] },
            ]

            [ui]
            width = 320
            height = 220
            direction = "column"
            background = "#101010"

            [[ui.children]]
            name = "editor"
            role = "multiline_text_input"
            text = "{note}"
            width = 300
            background = "#000000"
        "##;
        let mut ui = Ui::from_toml(source, Size::new(320.0, 220.0));
        let editor = ui.document().find("editor").unwrap();
        let point = Point::new(20.0, 10.0);
        assert_eq!(ui.hit_test(point), Some(editor));
        assert_eq!(ui.pointer_down(point), Some(editor));
        assert_eq!(ui.focused(), Some(editor));
        ui.pointer_up(point);
        assert!(ui.rich_command(
            editor,
            RichCommand::InsertTable {
                rows: 2,
                columns: 2
            }
        ));
        let document = rich_data(&ui);
        assert!(matches!(document.blocks[0], RichBlock::Table(_)));
        let typed = KeyInput::new(Key::Character("Cell".into()), KeyState::Pressed);
        ui.key(typed);
        let document = rich_data(&ui);
        let RichBlock::Table(table) = &document.blocks[0] else {
            panic!("table exists");
        };
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.rows[0].cells.len(), 2);
        let RichBlock::Paragraph(paragraph) = &table.rows[0].cells[0].blocks[0] else {
            panic!("cell paragraph exists");
        };
        assert_eq!(paragraph.text(), "Cell");
        assert!(ui.rich_command(editor, RichCommand::InsertTableRowBelow));
        assert!(ui.rich_command(editor, RichCommand::InsertTableColumnAfter));
        let document = rich_data(&ui);
        let RichBlock::Table(table) = &document.blocks[0] else {
            panic!("table exists");
        };
        assert_eq!(table.rows.len(), 3);
        assert_eq!(table.rows[0].cells.len(), 3);
        assert!(ui.rich_command(editor, RichCommand::RemoveTableRow));
        assert!(ui.rich_command(editor, RichCommand::RemoveTableColumn));
        let document = rich_data(&ui);
        let RichBlock::Table(table) = &document.blocks[0] else {
            panic!("table exists");
        };
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.rows[0].cells.len(), 2);
        assert!(ui.rich_command(editor, RichCommand::Undo));
        let document = rich_data(&ui);
        let RichBlock::Table(table) = &document.blocks[0] else {
            panic!("table exists");
        };
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.rows[0].cells.len(), 3);
        assert!(ui.rich_command(editor, RichCommand::Redo));
        let document = rich_data(&ui);
        let RichBlock::Table(table) = &document.blocks[0] else {
            panic!("table exists");
        };
        assert_eq!(table.rows[0].cells.len(), 2);
        assert!(
            ui.scene()
                .instances()
                .iter()
                .any(|instance| instance.kind == spes_paint::KIND_GLYPH)
        );
        assert!(
            ui.scene()
                .instances()
                .iter()
                .any(|instance| instance.kind == spes_paint::KIND_RECT)
        );
    }

    #[test]
    fn rich_editor_ime_cut_copy_selection_and_undo_redo_work() {
        let mut ui = Ui::from_toml(
            r##"
            [data.note]
            blocks = [{ kind = "paragraph", runs = [{ text = "Hello" }] }]

            [ui]
            width = 240
            height = 100

            [[ui.children]]
            name = "editor"
            role = "multiline_text_input"
            text = "{note}"
            width = 220
            height = 80
        "##,
            Size::new(240.0, 100.0),
        );
        let editor = ui.document().find("editor").unwrap();
        ui.set_focus(Some(editor));
        let area = ui.ime_cursor_area().expect("caret area exists");
        assert!(area.size.width > 0.0 && area.size.height > 0.0);
        assert!(ui.select_all());
        assert_eq!(ui.copy_selection().as_deref(), Some("Hello"));
        assert_eq!(ui.selection_transfer().unwrap().raw_text(), Some("Hello"));
        assert_eq!(ui.cut_selection().as_deref(), Some("Hello"));
        assert_eq!(rich_data(&ui).plain_text(), "");
        let commit = crate::ImeEvent::Commit("你好".into());
        assert_eq!(ui.ime(commit.clone()), UiEvent::Ime(commit));
        assert_eq!(rich_data(&ui).plain_text(), "你好");
        assert!(ui.undo());
        assert_eq!(rich_data(&ui).plain_text(), "");
        assert!(ui.redo());
        assert_eq!(rich_data(&ui).plain_text(), "你好");
        assert!(ui.select_all());
        assert!(ui.paste_text("a\nb"));
        assert_eq!(rich_data(&ui).plain_text(), "a\nb");
        assert!(matches!(rich_data(&ui).blocks[0], RichBlock::Paragraph(_)));
        assert!(matches!(rich_data(&ui).blocks[1], RichBlock::Paragraph(_)));
        let generation = ui.generation();
        let preedit = crate::ImeEvent::Preedit {
            text: "ni".into(),
            cursor: Some((2, 2)),
        };
        assert_eq!(ui.ime(preedit.clone()), UiEvent::Ime(preedit));
        assert_eq!(ui.ime_preedit().map(|(text, _)| text), Some("ni"));
        assert!(ui.generation() > generation);
        assert_eq!(rich_data(&ui).plain_text(), "a\nb");
        assert_eq!(ui.rich_editor_value(editor).as_deref(), Some("a\nbni"));
        let escape = KeyInput::new(Key::Named(NamedKey::Escape), KeyState::Pressed);
        assert_eq!(ui.key(escape), None);
        assert_eq!(ui.ime_preedit(), None);
        assert_eq!(rich_data(&ui).plain_text(), "a\nb");
        assert_eq!(ui.rich_editor_value(editor).as_deref(), Some("a\nb"));
        let preedit = crate::ImeEvent::Preedit {
            text: "ni".into(),
            cursor: Some((2, 2)),
        };
        ui.ime(preedit);
        let commit = crate::ImeEvent::Commit("你".into());
        assert_eq!(ui.ime(commit.clone()), UiEvent::Ime(commit));
        assert_eq!(ui.ime_preedit(), None);
        assert_eq!(rich_data(&ui).plain_text(), "a\nb你");
        assert!(ui.undo());
        assert_eq!(rich_data(&ui).plain_text(), "a\nb");
    }

    #[test]
    fn rich_multi_block_commands_and_list_tab_keys_route_through_ui() {
        let mut ui = Ui::from_toml(
            r##"
            [data.note]
            blocks = [
                { kind = "paragraph", runs = [{ text = "One" }] },
                { kind = "paragraph", runs = [{ text = "Two" }] },
            ]

            [ui]
            width = 240
            height = 140

            [[ui.children]]
            name = "editor"
            role = "multiline_text_input"
            text = "{note}"
            width = 220
            height = 120
        "##,
            Size::new(240.0, 140.0),
        );
        let editor = ui.document().find("editor").unwrap();
        ui.set_focus(Some(editor));
        assert!(ui.rich_command(editor, RichCommand::SelectAll));
        assert!(ui.rich_command(
            editor,
            RichCommand::SetBlock(spes_text::RichBlockKind::Heading(2))
        ));
        let document = rich_data(&ui);
        assert!(
            document
                .blocks
                .iter()
                .all(|block| matches!(block, RichBlock::Heading { level: 2, .. }))
        );
        assert!(ui.rich_command(
            editor,
            RichCommand::SetBlock(spes_text::RichBlockKind::Paragraph)
        ));
        assert!(ui.rich_command(
            editor,
            RichCommand::SetBlock(spes_text::RichBlockKind::List { ordered: false })
        ));
        assert!(matches!(
            &rich_data(&ui).blocks[0],
            RichBlock::List(list) if list.items.len() == 2
        ));
        assert_eq!(
            ui.semantic_action(
                editor,
                SemanticAction::SetTextSelection {
                    anchor: 4,
                    focus: 4
                }
            ),
            None
        );
        let tab = KeyInput::new(Key::Named(NamedKey::Tab), KeyState::Pressed);
        assert_eq!(ui.key(tab), None);
        let document = rich_data(&ui);
        let RichBlock::List(outer) = &document.blocks[0] else {
            panic!("list exists");
        };
        assert_eq!(outer.items.len(), 1);
        assert!(matches!(outer.items[0].last(), Some(RichBlock::List(_))));
        let back =
            KeyInput::new(Key::Named(NamedKey::Tab), KeyState::Pressed).with_modifiers(Modifiers {
                shift: true,
                ..Modifiers::default()
            });
        assert_eq!(ui.key(back), None);
        let document = rich_data(&ui);
        let RichBlock::List(outer) = &document.blocks[0] else {
            panic!("list exists");
        };
        assert_eq!(outer.items.len(), 2);
        assert!(ui.rich_command(editor, RichCommand::OutdentList));
        let document = rich_data(&ui);
        assert!(matches!(&document.blocks[0], RichBlock::List(list) if list.items.len() == 1));
        assert!(matches!(document.blocks[1], RichBlock::Paragraph(_)));
        assert!(ui.rich_command(editor, RichCommand::Undo));
        assert!(matches!(
            &rich_data(&ui).blocks[0],
            RichBlock::List(list) if list.items.len() == 2
        ));
        assert!(ui.rich_command(editor, RichCommand::Redo));
        assert_eq!(rich_data(&ui).blocks.len(), 2);
    }

    fn tab_input(shift: bool) -> KeyInput {
        KeyInput::new(Key::Named(NamedKey::Tab), KeyState::Pressed).with_modifiers(Modifiers {
            shift,
            ..Modifiers::default()
        })
    }

    fn typed(text: &str) -> KeyInput {
        KeyInput::new(Key::Character(text.into()), KeyState::Pressed)
    }

    #[test]
    fn rich_table_tab_navigation_header_alignment_and_undo_route_through_ui() {
        let mut ui = Ui::from_toml(
            r##"
            [data.note]
            blocks = [{ kind = "paragraph", runs = [{ text = "" }] }]

            [ui]
            width = 320
            height = 240

            [[ui.children]]
            name = "editor"
            role = "multiline_text_input"
            text = "{note}"
            width = 300
            height = 220
        "##,
            Size::new(320.0, 240.0),
        );
        let editor = ui.document().find("editor").unwrap();
        ui.set_focus(Some(editor));
        assert!(ui.rich_command(
            editor,
            RichCommand::InsertTable {
                rows: 2,
                columns: 2
            }
        ));
        assert_eq!(ui.key(typed("A")), None);
        assert_eq!(ui.key(tab_input(false)), None);
        assert_eq!(ui.key(typed("B")), None);
        assert_eq!(ui.key(tab_input(true)), None);
        assert_eq!(
            ui.key(KeyInput::new(
                Key::Named(NamedKey::Delete),
                KeyState::Pressed
            )),
            None
        );
        let cells = |ui: &Ui| -> Vec<Vec<String>> {
            let document = rich_data(ui);
            let RichBlock::Table(table) = &document.blocks[0] else {
                panic!("table exists");
            };
            table
                .rows
                .iter()
                .map(|row| {
                    row.cells
                        .iter()
                        .map(|cell| cell.blocks[0].paragraph_text().unwrap_or_default())
                        .collect()
                })
                .collect()
        };
        assert_eq!(
            cells(&ui),
            vec![
                vec!["".to_string(), "B".to_string()],
                vec!["".to_string(), "".to_string()]
            ]
        );
        assert!(ui.undo());
        assert_eq!(
            cells(&ui),
            vec![
                vec!["A".to_string(), "B".to_string()],
                vec!["".to_string(), "".to_string()]
            ]
        );
        assert_eq!(ui.key(tab_input(false)), None);
        assert_eq!(ui.key(tab_input(false)), None);
        assert_eq!(ui.key(typed("C")), None);
        assert_eq!(ui.key(tab_input(false)), None);
        assert_eq!(ui.key(typed("D")), None);
        assert_eq!(
            cells(&ui),
            vec![
                vec!["A".to_string(), "B".to_string()],
                vec!["C".to_string(), "D".to_string()]
            ]
        );
        assert_eq!(ui.key(tab_input(false)), None);
        assert_eq!(ui.key(typed("E")), None);
        assert_eq!(cells(&ui).len(), 3);
        assert_eq!(cells(&ui)[2], vec!["E".to_string(), "".to_string()]);
        assert!(ui.undo());
        assert_eq!(cells(&ui)[2], vec!["".to_string(), "".to_string()]);
        assert!(ui.undo());
        assert_eq!(cells(&ui).len(), 2);
        assert!(ui.rich_command(editor, RichCommand::ToggleTableHeaderRow));
        let document = rich_data(&ui);
        let RichBlock::Table(table) = &document.blocks[0] else {
            panic!("table exists");
        };
        assert!(table.rows[0].cells.iter().all(|cell| !cell.header));
        assert!(ui.rich_command(
            editor,
            RichCommand::SetTableColumnAlignment(Some(spes_data::TextAlign::Center))
        ));
        let document = rich_data(&ui);
        let RichBlock::Table(table) = &document.blocks[0] else {
            panic!("table exists");
        };
        assert_eq!(table.alignments.len(), 2);
        assert!(ui.rich_command(editor, RichCommand::Undo));
        let document = rich_data(&ui);
        let RichBlock::Table(table) = &document.blocks[0] else {
            panic!("table exists");
        };
        assert_eq!(table.alignments, vec![None, None]);
        assert!(ui.rich_command(editor, RichCommand::Undo));
        let document = rich_data(&ui);
        let RichBlock::Table(table) = &document.blocks[0] else {
            panic!("table exists");
        };
        assert!(table.rows[0].cells.iter().all(|cell| cell.header));
    }

    #[test]
    fn rich_semantics_expose_structure_links_selection_and_navigation() {
        let source = r##"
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
                { kind = "table", alignments = ["left", "right"], rows = [
                    { cells = [
                        { header = true, blocks = [{ kind = "paragraph", runs = [{ text = "A" }] }] },
                        { header = true, blocks = [{ kind = "paragraph", runs = [{ text = "B" }] }] },
                    ] },
                    { cells = [
                        { blocks = [{ kind = "paragraph", runs = [{ text = "C" }] }] },
                        { blocks = [{ kind = "paragraph", runs = [{ text = "D" }] }] },
                    ] },
                ] },
                { kind = "paragraph", runs = [{ text = "tail" }] },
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
        "##;
        let mut ui = Ui::from_toml(source, Size::new(360.0, 320.0));
        let editor = ui.document().find("editor").unwrap();
        ui.set_focus(Some(editor));
        let semantics = ui.semantics();
        let canonical = "Title\nSee site\none\ntwo\nA\nB\nC\nD\ntail";
        let editor_node = semantics
            .nodes
            .iter()
            .find(|node| node.id == SemanticId::Node(editor))
            .unwrap();
        assert!(editor_node.rich);
        assert_eq!(editor_node.value.as_deref(), Some(canonical));
        let rich_nodes: Vec<&crate::SemanticsNode> = semantics
            .nodes
            .iter()
            .filter(|node| matches!(node.id, SemanticId::Rich { .. }))
            .collect();
        let heading = rich_nodes
            .iter()
            .find(|node| node.role == spes_document::Role::Heading)
            .expect("heading semantics exist");
        assert_eq!(heading.level, Some(1));
        assert_eq!(heading.label.as_deref(), Some("Title"));
        assert!(heading.focusable);
        assert!(heading.bounds.size.height > 0.0);
        let heading_id = heading.id;
        let link = rich_nodes
            .iter()
            .find(|node| node.role == spes_document::Role::Link)
            .expect("link semantics exist");
        assert_eq!(link.label.as_deref(), Some("site"));
        assert_eq!(link.description.as_deref(), Some("https://spes.dev"));
        assert!(link.clickable && link.focusable);
        let link_id = link.id;
        let parent = semantics
            .nodes
            .iter()
            .find(|node| Some(node.id) == link.parent)
            .expect("link parent exists");
        assert_eq!(parent.role, spes_document::Role::Paragraph);
        assert_eq!(parent.label.as_deref(), Some("See site"));
        let list = rich_nodes
            .iter()
            .find(|node| node.role == spes_document::Role::List)
            .expect("list semantics exist");
        assert_eq!(list.size_of_set, Some(2));
        let items: Vec<&crate::SemanticsNode> = rich_nodes
            .iter()
            .copied()
            .filter(|node| {
                node.role == spes_document::Role::ListItem && node.parent == Some(list.id)
            })
            .collect();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].position_in_set, Some(0));
        assert_eq!(items[1].position_in_set, Some(1));
        assert_eq!(items[0].size_of_set, None);
        let table = rich_nodes
            .iter()
            .find(|node| node.role == spes_document::Role::Table)
            .expect("table semantics exist");
        assert_eq!(table.row_count, Some(2));
        assert_eq!(table.column_count, Some(2));
        let cells: Vec<&crate::SemanticsNode> = rich_nodes
            .iter()
            .copied()
            .filter(|node| {
                matches!(
                    node.role,
                    spes_document::Role::Cell | spes_document::Role::ColumnHeader
                )
            })
            .collect();
        assert_eq!(cells.len(), 4);
        let header_a = cells
            .iter()
            .find(|node| node.label.as_deref() == Some("A"))
            .unwrap();
        assert_eq!(header_a.role, spes_document::Role::ColumnHeader);
        assert_eq!(
            (header_a.row_index, header_a.column_index),
            (Some(0), Some(0))
        );
        let cell_d = cells
            .iter()
            .find(|node| node.label.as_deref() == Some("D"))
            .unwrap();
        assert_eq!(cell_d.role, spes_document::Role::Cell);
        assert_eq!((cell_d.row_index, cell_d.column_index), (Some(1), Some(1)));
        let selection_start = canonical.find("one").unwrap();
        let selection_end = selection_start + "one\ntwo".len();
        assert_eq!(
            ui.semantic_action(
                editor,
                SemanticAction::SetTextSelection {
                    anchor: selection_start,
                    focus: selection_end,
                }
            ),
            None
        );
        assert_eq!(ui.copy_selection().as_deref(), Some("one\ntwo"));
        let after_selection = ui.semantics();
        let editor_node = after_selection
            .nodes
            .iter()
            .find(|node| node.id == SemanticId::Node(editor))
            .unwrap();
        assert_eq!(
            editor_node.text_selection,
            Some(crate::SemanticsTextSelection {
                anchor: selection_start,
                focus: selection_end,
            })
        );
        ui.semantic_action(
            editor,
            SemanticAction::SetTextSelection {
                anchor: 0,
                focus: 0,
            },
        );
        let link_start = canonical.find("site").unwrap();
        let table_start = canonical.find("A").unwrap();
        ui.semantic_action(
            editor,
            SemanticAction::RichNavigate(RichNavigation::NextLink),
        );
        let semantics = ui.semantics();
        let editor_node = semantics
            .nodes
            .iter()
            .find(|node| node.id == SemanticId::Node(editor))
            .unwrap();
        assert_eq!(
            editor_node.text_selection,
            Some(crate::SemanticsTextSelection {
                anchor: link_start,
                focus: link_start,
            })
        );
        ui.semantic_action(
            editor,
            SemanticAction::RichNavigate(RichNavigation::NextTable),
        );
        let semantics = ui.semantics();
        let editor_node = semantics
            .nodes
            .iter()
            .find(|node| node.id == SemanticId::Node(editor))
            .unwrap();
        assert_eq!(
            editor_node.text_selection,
            Some(crate::SemanticsTextSelection {
                anchor: table_start,
                focus: table_start,
            })
        );
        ui.semantic_action(
            editor,
            SemanticAction::RichNavigate(RichNavigation::PreviousHeading),
        );
        let semantics = ui.semantics();
        let editor_node = semantics
            .nodes
            .iter()
            .find(|node| node.id == SemanticId::Node(editor))
            .unwrap();
        assert_eq!(
            editor_node.text_selection,
            Some(crate::SemanticsTextSelection {
                anchor: 0,
                focus: 0,
            })
        );
        let heading_action = ui.semantic_action_id(heading_id, SemanticAction::Focus);
        assert_eq!(heading_action, Some(UiEvent::FocusChanged(Some(editor))));
        let clicked = ui.semantic_action_id(link_id, SemanticAction::Click);
        assert_eq!(
            clicked,
            Some(UiEvent::LinkActivated {
                node: editor,
                target: "https://spes.dev".to_string(),
            })
        );
    }

    #[test]
    fn rich_editor_word_and_line_selection_and_word_deletion() {
        let mut ui = Ui::from_toml(
            r##"
            [data.note]
            blocks = [{ kind = "paragraph", runs = [{ text = "Hello brave world" }] }]

            [ui]
            width = 300
            height = 120

            [[ui.children]]
            name = "editor"
            role = "multiline_text_input"
            text = "{note}"
            width = 280
            height = 80
            color = "#ffffff"
            font_size = 18
            background = "#000000"
            pointer = true
            focusable = true
            "##,
            Size::new(300.0, 120.0),
        );
        let editor = ui.document().find("editor").unwrap();
        let point = Point::new(5.0, 10.0);
        assert_eq!(ui.pointer_down(point), Some(editor));
        ui.pointer_up(point);
        assert_eq!(ui.pointer_down(point), Some(editor));
        ui.pointer_up(point);
        assert_eq!(ui.copy_selection().as_deref(), Some("Hello"));
        assert_eq!(ui.pointer_down(point), Some(editor));
        ui.pointer_up(point);
        assert_eq!(ui.copy_selection().as_deref(), Some("Hello brave world"));
        let escape = KeyInput::new(Key::Named(NamedKey::Escape), KeyState::Pressed);
        ui.key(escape);
        let end =
            KeyInput::new(Key::Named(NamedKey::End), KeyState::Pressed).with_modifiers(Modifiers {
                super_key: true,
                ..Modifiers::default()
            });
        ui.key(end);
        let word_backspace = KeyInput::new(Key::Named(NamedKey::Backspace), KeyState::Pressed)
            .with_modifiers(Modifiers {
                super_key: true,
                ..Modifiers::default()
            });
        ui.key(word_backspace);
        assert_eq!(rich_data(&ui).plain_text(), "Hello brave");
    }

    #[test]
    fn declarative_editing_commands_format_focused_rich_text_and_tables() {
        let source = r##"
            [data.note]
            blocks = [
                { kind = "paragraph", runs = [{ text = "Hello" }] },
                { kind = "paragraph", runs = [{ text = "world" }] },
            ]

            [ui]
            width = 360
            height = 420
            direction = "column"

            [[ui.children]]
            name = "editor"
            role = "multiline_text_input"
            text = "{note}"
            width = 320
            height = 180

            [[ui.children]]
            name = "center"
            role = "button"
            text = "Center"
            on_click = "align_center"
            focusable = true
            width = 120
            height = 28

            [[ui.children]]
            name = "clear"
            role = "button"
            text = "Clear"
            on_click = "clear_formatting"
            focusable = true
            width = 120
            height = 28
        "##;
        let mut ui = Ui::from_toml(source, Size::new(360.0, 420.0));
        let editor = ui.document().find("editor").unwrap();
        let center = ui.document().find("center").unwrap();
        ui.set_focus(Some(editor));
        assert!(ui.select_all());
        assert!(ui.invoke_action("italic", None));
        let document = rich_data(&ui);
        for block in &document.blocks {
            let RichBlock::Paragraph(paragraph) = block else {
                panic!("the formatted block is a paragraph");
            };
            assert!(
                paragraph
                    .runs
                    .iter()
                    .all(|run| run.style.contains_key("font_style"))
            );
        }
        ui.set_focus(Some(center));
        assert_eq!(ui.focused(), Some(center));
        assert!(ui.invoke_action("align_center", None));
        let document = rich_data(&ui);
        for block in &document.blocks {
            let RichBlock::Paragraph(paragraph) = block else {
                panic!("the aligned block is a paragraph");
            };
            assert_eq!(paragraph.align, Some(spes_data::TextAlign::Center));
        }
        ui.set_focus(Some(editor));
        assert!(ui.select_all());
        assert!(ui.invoke_action("strikethrough", None));
        let document = rich_data(&ui);
        assert!(document.blocks.iter().all(|block| match block {
            RichBlock::Paragraph(paragraph) => paragraph.runs.iter().all(|run| {
                run.style
                    .get("text_decoration")
                    .and_then(|value| value.as_text().contains("strikethrough").then_some(()))
                    .is_some()
            }),
            _ => false,
        }));
        assert!(ui.invoke_action("clear_formatting", None));
        let document = rich_data(&ui);
        assert!(document.blocks.iter().all(|block| match block {
            RichBlock::Paragraph(paragraph) => {
                paragraph.runs.iter().all(|run| run.style.is_empty())
            }
            _ => false,
        }));
        let events = ui.take_events();
        assert!(events.iter().any(|event| matches!(
            event,
            UiEvent::Action { name, .. } if name == "clear_formatting"
        )));

        let block_source = r##"
            [data.note]
            blocks = [
                { kind = "paragraph", runs = [{ text = "Title" }] },
            ]

            [ui]
            width = 320
            height = 220

            [[ui.children]]
            name = "editor"
            role = "multiline_text_input"
            text = "{note}"
            width = 280
            height = 100
        "##;
        let mut ui = Ui::from_toml(block_source, Size::new(320.0, 220.0));
        let editor = ui.document().find("editor").unwrap();
        ui.set_focus(Some(editor));
        assert!(ui.select_all());
        assert!(ui.invoke_action("heading_2", None));
        assert!(matches!(
            rich_data(&ui).blocks[0],
            RichBlock::Heading { level: 2, .. }
        ));
        assert!(ui.invoke_action("align_right", None));
        let RichBlock::Heading { paragraph, .. } = &rich_data(&ui).blocks[0] else {
            panic!("the heading stays a heading");
        };
        assert_eq!(paragraph.align, Some(spes_data::TextAlign::Right));
        assert!(ui.invoke_action("bullet_list", None));
        assert!(matches!(rich_data(&ui).blocks[0], RichBlock::List(_)));
        assert!(ui.invoke_action("numbered_list", None));
        let RichBlock::List(list) = &rich_data(&ui).blocks[0] else {
            panic!("the numbered block is a list");
        };
        assert!(list.ordered);

        let table_source = r##"
            [data.note]
            blocks = [{ kind = "paragraph", runs = [{ text = "" }] }]

            [ui]
            width = 320
            height = 220

            [[ui.children]]
            name = "editor"
            role = "multiline_text_input"
            text = "{note}"
            width = 280
            height = 100
        "##;
        let mut ui = Ui::from_toml(table_source, Size::new(320.0, 220.0));
        let editor = ui.document().find("editor").unwrap();
        ui.set_focus(Some(editor));
        assert!(ui.invoke_action("insert_table_2x2", None));
        let document = rich_data(&ui);
        let RichBlock::Table(table) = &document.blocks[0] else {
            panic!("the inserted block is a table");
        };
        assert_eq!(table.rows.len(), 2);
        assert!(table.rows.iter().all(|row| row.cells.len() == 2));
    }

    #[test]
    fn declarative_editing_commands_style_and_clear_plain_text() {
        let source = r##"
            [data]
            note = "Hello world"

            [ui]
            width = 280
            height = 120

            [[ui.children]]
            name = "field"
            role = "text_input"
            text = "{note}"
            focusable = true
            width = 220
            height = 36
        "##;
        let mut ui = Ui::from_toml(source, Size::new(280.0, 120.0));
        let field = ui.document().find("field").unwrap();
        ui.set_focus(Some(field));
        assert!(ui.select_all());
        assert!(ui.invoke_action("bold", None));
        assert!(ui.invoke_action("strikethrough", None));
        let stored = ui.store().expect(&Path::parse("note"));
        let rich = stored.as_rich_text();
        assert_eq!(rich.text(), "Hello world");
        assert!(
            rich.spans().iter().all(|span| {
                span.style.get("font_weight") == Some(&Value::Int(700))
                    && span
                        .style
                        .get("text_decoration")
                        .is_some_and(|value| value.as_text().contains("strikethrough"))
            }),
            "{rich:?}"
        );
        assert!(ui.invoke_action("clear_formatting", None));
        let stored = ui.store().expect(&Path::parse("note"));
        assert_eq!(stored.as_text(), "Hello world");
        assert!(stored.as_rich_text().spans().is_empty());
    }
}
