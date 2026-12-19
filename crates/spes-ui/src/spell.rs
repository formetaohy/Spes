use super::{Ui, UiResources};
use spes_document::{Display, NodeId};
use spes_locale::Locale;
use spes_text::{SpellingIssue, rich_spelling_text};
use std::collections::HashSet;

pub(crate) const MENU_SPELL_ACTION_PREFIX: &str = "\0spes-spell:";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpellRequest {
    pub node: NodeId,
    pub revision: u64,
    pub text: String,
    pub locale: Locale,
}

pub(crate) struct SpellEntry {
    revision: u64,
    signature: (Locale, String),
}

impl Ui {
    pub(crate) fn sync_spelling_state(&mut self) -> bool {
        let locale = self.locale().clone();
        let ids = self.document.preorder();
        let mut active = HashSet::new();
        let mut changed = false;
        for id in ids {
            let node = self.document.node(id);
            if !node.spellcheck() {
                continue;
            }
            let Some(resolved) = self.resolved.get(&id) else {
                continue;
            };
            if resolved.style.display == Display::None {
                continue;
            }
            let text = if let Some(document) = &resolved.document {
                rich_spelling_text(document)
            } else {
                resolved.text.clone().unwrap_or_default()
            };
            active.insert(id);
            let signature = (locale.clone(), text.clone());
            if self
                .spell_entries
                .get(&id)
                .is_some_and(|entry| entry.signature == signature)
            {
                continue;
            }
            let revision = self.spell_revision + 1;
            self.spell_revision = revision;
            self.spell_entries.insert(
                id,
                SpellEntry {
                    revision,
                    signature,
                },
            );
            if self.spell_issues.remove(&id).is_some() {
                self.scene_painter.invalidate(id);
                changed = true;
            }
            if !text.is_empty() {
                self.spell_requests.push(SpellRequest {
                    node: id,
                    revision,
                    text,
                    locale: locale.clone(),
                });
            }
        }
        let stale: Vec<NodeId> = self
            .spell_entries
            .keys()
            .copied()
            .filter(|id| !active.contains(id))
            .collect();
        for id in stale {
            self.spell_entries.remove(&id);
            if self.spell_issues.remove(&id).is_some() {
                self.scene_painter.invalidate(id);
                changed = true;
            }
        }
        changed
    }

    pub fn spelling_issues(&self, node: NodeId) -> &[SpellingIssue] {
        self.spell_issues.get(&node).map_or(&[], Vec::as_slice)
    }

    pub fn take_spell_requests(&mut self) -> Vec<SpellRequest> {
        std::mem::take(&mut self.spell_requests)
    }

    pub fn apply_spell_issues(
        &mut self,
        node: NodeId,
        revision: u64,
        issues: Vec<SpellingIssue>,
    ) -> bool {
        self.with_resources(|ui, resources| {
            ui.apply_spell_issues_with(resources, node, revision, issues)
        })
    }

    pub(crate) fn apply_spell_issues_with(
        &mut self,
        resources: &mut UiResources,
        node: NodeId,
        revision: u64,
        issues: Vec<SpellingIssue>,
    ) -> bool {
        let Some(entry) = self.spell_entries.get(&node) else {
            return false;
        };
        if entry.revision != revision {
            return false;
        }
        let text = entry.signature.1.as_str();
        for issue in &issues {
            assert!(
                issue.end() <= text.len()
                    && text.is_char_boundary(issue.start())
                    && text.is_char_boundary(issue.end())
                    && text.get(issue.start()..issue.end()) == Some(issue.word()),
                "a spelling issue covers its word inside the checked text"
            );
        }
        if self.spell_issues.get(&node) == Some(&issues) {
            return false;
        }
        if issues.is_empty() {
            self.spell_issues.remove(&node);
        } else {
            self.spell_issues.insert(node, issues);
        }
        self.scene_painter.invalidate(node);
        self.spell_dirty = true;
        self.update_with(resources);
        true
    }

    pub(crate) fn spelling_issue_index_at_caret(&self, node: NodeId) -> Option<usize> {
        let issues = self.spell_issues.get(&node)?;
        let focus = if self.is_rich_node(node) {
            let (_, focus) = self.rich_editors.get(&node)?.selection_plain_offsets();
            focus
        } else {
            let (_, focus) = self.editors.get(&node)?.selection_offsets();
            focus
        };
        issues
            .iter()
            .position(|issue| issue.start() <= focus && focus <= issue.end())
    }

    pub fn apply_spelling_suggestion(
        &mut self,
        node: NodeId,
        index: usize,
        replacement: &str,
    ) -> bool {
        self.with_resources(|ui, resources| {
            ui.apply_spelling_suggestion_with(resources, node, index, replacement)
        })
    }

    pub(crate) fn apply_spelling_suggestion_with(
        &mut self,
        resources: &mut UiResources,
        node: NodeId,
        index: usize,
        replacement: &str,
    ) -> bool {
        self.update_with(resources);
        let Some(issue) = self
            .spell_issues
            .get(&node)
            .and_then(|issues| issues.get(index))
            .cloned()
        else {
            return false;
        };
        if !self.is_editable_enabled(node) {
            return false;
        }
        self.finish_edit_session();
        if self.is_rich_node(node) {
            if !self.rich_editors.contains_key(&node) {
                let Some(document) = self
                    .resolved
                    .get(&node)
                    .and_then(|resolved| resolved.document.clone())
                else {
                    return false;
                };
                self.rich_editors
                    .insert(node, spes_text::RichTextEditor::new(document));
            }
            let editor = self
                .rich_editors
                .get_mut(&node)
                .expect("the rich editor exists");
            editor.set_selection_offsets(issue.start(), issue.end());
            if !editor.insert_text(replacement) {
                return false;
            }
            self.commit_rich_editor_isolated(resources, node);
            return true;
        }
        let Some(editor) = self.editors.get_mut(&node) else {
            return false;
        };
        editor.set_selection_offsets(issue.start(), issue.end());
        if !editor.insert(replacement) {
            return false;
        }
        self.commit_editor_isolated(resources, node);
        true
    }

    pub(crate) fn apply_spelling_menu_action(
        &mut self,
        resources: &mut UiResources,
        issue_index: usize,
        suggestion_index: usize,
    ) -> bool {
        let Some(node) = self.command_target_node() else {
            return false;
        };
        let Some(replacement) = self
            .spell_issues
            .get(&node)
            .and_then(|issues| issues.get(issue_index))
            .and_then(|issue| issue.suggestions().get(suggestion_index))
            .cloned()
        else {
            return false;
        };
        self.apply_spelling_suggestion_with(resources, node, issue_index, &replacement)
    }
}

#[cfg(test)]
mod tests {
    use crate::{Ui, UiEvent};
    use spes_data::Path;
    use spes_geometry::Size;
    use spes_text::SpellingIssue;

    const PLAIN: &str = r##"
        [data]
        note = "teh wrld"

        [ui]
        width = 360
        height = 220
        direction = "column"

        [[ui.children]]
        name = "editor"
        role = "multiline_text_input"
        text = "{note}"
        spellcheck = true
        focusable = true
        width = 300
        height = 80
    "##;

    fn has_proofing_mark(ui: &Ui) -> bool {
        ui.scene().instances().iter().any(|instance| {
            instance.kind == spes_paint::KIND_RECT
                && instance.color[0] > instance.color[1] * 2.0
                && instance.color[1] < 0.2
        })
    }

    #[test]
    fn plain_text_spell_requests_apply_marks_and_replace_suggestions() {
        let mut ui = Ui::from_toml(PLAIN, Size::new(360.0, 220.0));
        let editor = ui.document().find("editor").unwrap();
        let requests = ui.take_spell_requests();
        assert_eq!(requests.len(), 1);
        let request = requests[0].clone();
        assert_eq!(request.node, editor);
        assert_eq!(request.text, "teh wrld");
        assert_eq!(request.locale, ui.locale().clone());
        let issue = SpellingIssue::new(0, 3, "teh", vec!["the".to_string()]);
        assert!(!ui.apply_spell_issues(editor, request.revision + 1, vec![issue.clone()]));
        assert!(!has_proofing_mark(&ui));
        assert!(ui.apply_spell_issues(editor, request.revision, vec![issue.clone()]));
        assert_eq!(ui.spelling_issues(editor), &[issue]);
        assert!(has_proofing_mark(&ui));
        assert!(ui.take_spell_requests().is_empty());

        assert!(ui.apply_spelling_suggestion(editor, 0, "the"));
        assert_eq!(
            ui.store().expect(&Path::parse("note")).as_text(),
            "the wrld"
        );
        assert!(ui.spelling_issues(editor).is_empty());
        assert!(!has_proofing_mark(&ui));
        let requests = ui.take_spell_requests();
        assert_eq!(requests.len(), 1);
        assert!(requests[0].revision > request.revision);
        assert_eq!(requests[0].text, "the wrld");
        assert!(ui.take_events().iter().any(|event| matches!(
            event,
            UiEvent::TextChanged { node, text } if *node == editor && text == "the wrld"
        )));
    }

    #[test]
    fn rich_text_spell_issues_map_to_layout_and_replace_words() {
        let source = r##"
            [data.note]
            blocks = [
                { kind = "heading", level = 1, runs = [{ text = "Title" }] },
                { kind = "paragraph", runs = [{ text = "Hello wrld", font_weight = 700 }] },
                { kind = "code", text = "let broken = true;" },
            ]

            [ui]
            width = 360
            height = 240
            direction = "column"

            [[ui.children]]
            name = "editor"
            role = "multiline_text_input"
            text = "{note}"
            spellcheck = true
            width = 300
            height = 160
        "##;
        let mut ui = Ui::from_toml(source, Size::new(360.0, 240.0));
        let editor = ui.document().find("editor").unwrap();
        let requests = ui.take_spell_requests();
        assert_eq!(requests.len(), 1);
        let request = requests[0].clone();
        let text = &request.text;
        let start = text.find("wrld").unwrap();
        let end = start + "wrld".len();
        let issue = SpellingIssue::new(start, end, "wrld", vec!["world".to_string()]);
        assert!(ui.apply_spell_issues(editor, request.revision, vec![issue]));
        assert!(has_proofing_mark(&ui));
        assert!(ui.apply_spelling_suggestion(editor, 0, "world"));
        let document = ui
            .store()
            .expect(&Path::parse("note"))
            .as_document()
            .clone();
        let spes_data::RichBlock::Paragraph(paragraph) = &document.blocks[1] else {
            panic!("the edited paragraph remains a paragraph");
        };
        assert_eq!(paragraph.text(), "Hello world");
        assert!(ui.spelling_issues(editor).is_empty());
        let requests = ui.take_spell_requests();
        assert_eq!(requests.len(), 1);
        assert!(requests[0].revision > request.revision);
        assert!(requests[0].text.starts_with("Title\nHello world\n"));
    }

    #[test]
    fn non_spellchecked_inputs_do_not_request_checks_and_locale_requeues() {
        let source = r##"
            [data]
            draft = "teh"

            [ui]
            width = 200
            height = 120

            [[ui.children]]
            name = "field"
            role = "text_input"
            text = "{draft}"
            spellcheck = false
            focusable = true
            width = 160
            height = 32
        "##;
        let mut ui = Ui::from_toml(source, Size::new(200.0, 120.0));
        assert!(ui.take_spell_requests().is_empty());

        let source = r##"
            [data]
            draft = "teh"

            [ui]
            width = 200
            height = 120

            [[ui.children]]
            name = "field"
            role = "text_input"
            text = "{draft}"
            spellcheck = true
            focusable = true
            width = 160
            height = 32
        "##;
        let mut ui = Ui::from_toml(source, Size::new(200.0, 120.0));
        let field = ui.document().find("field").unwrap();
        let request = ui.take_spell_requests().remove(0);
        assert_eq!(request.locale.as_str(), "en-US");
        assert!(ui.set_locale(spes_locale::Locale::parse("de-DE")));
        let requests = ui.take_spell_requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].locale.as_str(), "de-DE");
        assert!(requests[0].revision > request.revision);
        let issue = SpellingIssue::new(0, 3, "teh", Vec::new());
        assert!(!ui.apply_spell_issues(field, request.revision, vec![issue]));
    }
}
