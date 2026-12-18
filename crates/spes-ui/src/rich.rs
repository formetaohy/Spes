use super::{Ui, UiEvent, UiResources};
use spes_data::{RichDocument, TextAlign, style_decoration, style_is_italic, style_weight};
use spes_document::{NodeId, TextDecoration, TextStylePatch, UnderlineStyle};
use spes_geometry::Point;
use spes_text::{
    EditorMotion, RichBlockKind, RichDocumentLayout, RichDocumentPos, RichTextEditor,
    layout_rich_document,
};
use spes_transfer::TransferData;

#[derive(Clone, Debug, PartialEq)]
pub enum RichCommand {
    SetBlock(RichBlockKind),
    SetAlignment(Option<TextAlign>),
    SetLink(Option<String>),
    IndentList,
    OutdentList,
    InsertTable { rows: usize, columns: usize },
    InsertTableRow,
    InsertTableColumn,
    RemoveTableRow,
    RemoveTableColumn,
    Undo,
    Redo,
    SelectAll,
}

pub(crate) fn rich_layout(
    resources: &mut UiResources,
    document: &RichDocument,
    style: &spes_document::Style,
    width: f32,
) -> RichDocumentLayout {
    let base = spes_layout::text_format(&style.text);
    layout_rich_document(&mut resources.text, document, &base, width)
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
        let changed = self
            .store
            .set_exact(&path, spes_data::Value::RichDocument(document.clone()));
        if changed {
            self.events.push(UiEvent::TextChanged {
                node: id,
                text: document.plain_text(),
            });
        }
        self.update_with(resources);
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
        ))
    }

    pub(crate) fn rich_editor_click(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        point: Point,
    ) {
        if self.cancel_preedit_for(Some(id)) {
            self.refresh_editor_scene(resources);
        }
        let Some((origin, _)) = self.text_input_geometry(id) else {
            return;
        };
        let local = self.layout.transform(id).inverse().apply(point);
        let Some(resolved) = self.resolved.get(&id) else {
            return;
        };
        let Some(document) = resolved.document.clone() else {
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
        let previous = self
            .rich_editors
            .get(&id)
            .expect("the rich editor exists")
            .document()
            .clone();
        let changed = self
            .rich_editors
            .get_mut(&id)
            .expect("the rich editor exists")
            .click(
                &mut resources.text,
                &layout,
                local.x - origin.x,
                local.y - origin.y,
            );
        let document_changed = self
            .rich_editors
            .get(&id)
            .expect("the rich editor exists")
            .document()
            != &previous;
        if document_changed {
            self.commit_rich_editor(resources, id);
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
        let Some((origin, _)) = self.text_input_geometry(id) else {
            return;
        };
        if !self.rich_editors.contains_key(&id) {
            return;
        }
        let local = self.layout.transform(id).inverse().apply(point);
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
            .drag(
                &mut resources.text,
                &layout,
                local.x - origin.x,
                local.y - origin.y,
            );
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
            self.commit_rich_editor(resources, id);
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
            _ => return false,
        };
        self.rich_apply_patch(resources, id, &patch)
    }

    pub fn rich_command(&mut self, node: NodeId, command: RichCommand) -> bool {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            if !ui.document.contains(node)
                || !ui.is_editable_enabled(node)
                || !ui.is_rich_node(node)
            {
                return false;
            }
            ui.rich_apply_call(resources, node, |editor| match command {
                RichCommand::SetBlock(kind) => editor.set_block_kind(kind),
                RichCommand::SetAlignment(align) => editor.set_alignment(align),
                RichCommand::SetLink(link) => editor.set_link(link.as_deref()),
                RichCommand::IndentList => editor.indent_list_item(),
                RichCommand::OutdentList => editor.outdent_list_item(),
                RichCommand::InsertTable { rows, columns } => editor.insert_table(rows, columns),
                RichCommand::InsertTableRow => editor.insert_table_row(),
                RichCommand::InsertTableColumn => editor.insert_table_column(),
                RichCommand::RemoveTableRow => editor.remove_table_row(),
                RichCommand::RemoveTableColumn => editor.remove_table_column(),
                RichCommand::Undo => editor.undo(),
                RichCommand::Redo => editor.redo(),
                RichCommand::SelectAll => editor.select_all(),
            })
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
                self.commit_rich_editor(resources, id);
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
        self.rich_edit_finished(resources, id, changed);
        changed
    }

    pub(crate) fn rich_paste_text(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        text: &str,
    ) -> bool {
        self.cancel_preedit_for(Some(id));
        let changed = self
            .rich_editors
            .get_mut(&id)
            .is_some_and(|editor| editor.paste_text(text));
        self.rich_edit_finished(resources, id, changed);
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

    pub(crate) fn rich_undo_with(&mut self, resources: &mut UiResources, id: NodeId) -> bool {
        let cancelled = self.cancel_preedit_for(Some(id));
        let changed = self
            .rich_editors
            .get_mut(&id)
            .is_some_and(|editor| editor.undo());
        if changed {
            self.commit_rich_editor(resources, id);
        } else if cancelled {
            self.refresh_editor_scene(resources);
        }
        changed
    }

    pub(crate) fn rich_redo_with(&mut self, resources: &mut UiResources, id: NodeId) -> bool {
        let cancelled = self.cancel_preedit_for(Some(id));
        let changed = self
            .rich_editors
            .get_mut(&id)
            .is_some_and(|editor| editor.redo());
        if changed {
            self.commit_rich_editor(resources, id);
        } else if cancelled {
            self.refresh_editor_scene(resources);
        }
        changed
    }

    pub(crate) fn rich_move_cursor(
        &mut self,
        resources: &mut UiResources,
        id: NodeId,
        motion: EditorMotion,
        extend: bool,
    ) -> bool {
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
        let document = document_from_plain(text);
        let Some(editor) = self.rich_editors.get_mut(&id) else {
            return false;
        };
        editor.set_document(document);
        self.commit_rich_editor(resources, id);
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
            self.commit_rich_editor(resources, id);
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
        let (anchor, focus) = positions_from_offsets(editor.document(), anchor, focus);
        editor.set_selection(anchor, focus);
        self.refresh_editor_scene(resources);
    }
}

fn positions_from_offsets(
    document: &RichDocument,
    anchor: usize,
    focus: usize,
) -> (RichDocumentPos, RichDocumentPos) {
    let mut lengths = Vec::new();
    collect_leaf_lengths(document, &mut lengths);
    let position = |offset: usize| {
        let mut cursor = 0usize;
        for (leaf, (_, length)) in lengths.iter().enumerate() {
            if offset <= cursor + length || leaf + 1 == lengths.len() {
                let byte = offset.saturating_sub(cursor).min(*length);
                return RichDocumentPos { leaf, byte };
            }
            cursor += length + 1;
        }
        RichDocumentPos { leaf: 0, byte: 0 }
    };
    (position(anchor), position(focus))
}

fn document_from_plain(text: &str) -> RichDocument {
    let blocks = text
        .split('\n')
        .map(spes_data::RichBlock::paragraph)
        .collect();
    RichDocument::new(blocks)
}

fn collect_leaf_lengths(document: &RichDocument, out: &mut Vec<(usize, usize)>) {
    fn block_length(block: &spes_data::RichBlock) -> usize {
        match block {
            spes_data::RichBlock::Paragraph(paragraph)
            | spes_data::RichBlock::Heading { paragraph, .. } => paragraph.text_len(),
            spes_data::RichBlock::CodeBlock { text, .. } => text.len(),
            _ => panic!("a leaf block has text"),
        }
    }
    fn walk(blocks: &[spes_data::RichBlock], out: &mut Vec<(usize, usize)>) {
        for block in blocks {
            match block {
                spes_data::RichBlock::Paragraph(_)
                | spes_data::RichBlock::Heading { .. }
                | spes_data::RichBlock::CodeBlock { .. } => {
                    out.push((out.len(), block_length(block)));
                }
                spes_data::RichBlock::List(list) => {
                    for item in &list.items {
                        walk(item, out);
                    }
                }
                spes_data::RichBlock::Table(table) => {
                    for row in &table.rows {
                        for cell in &row.cells {
                            walk(&cell.blocks, out);
                        }
                    }
                }
                spes_data::RichBlock::BlockQuote(blocks) => walk(blocks, out),
            }
        }
    }
    walk(&document.blocks, out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Key, KeyInput, KeyState, Modifiers, NamedKey, SemanticAction, Ui, UiEvent};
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
        assert!(ui.rich_command(editor, RichCommand::InsertTableRow));
        assert!(ui.rich_command(editor, RichCommand::InsertTableColumn));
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
}
