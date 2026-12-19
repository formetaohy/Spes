use super::{Ui, UiResources, sanitize_single_line};
use spes_document::NodeId;
use spes_paint::SearchHighlight;
use spes_text::{RichTextEditor, SearchQuery, TextSearchMatch};
use std::collections::HashMap;

pub(crate) struct SearchSession {
    query: SearchQuery,
    source: String,
    matches: Vec<TextSearchMatch>,
    current: Option<usize>,
}

impl Ui {
    pub(crate) fn sync_search_sessions(&mut self) {
        let ids: Vec<NodeId> = self.searches.keys().copied().collect();
        for id in ids {
            if !self.document.contains(id) {
                self.searches.remove(&id);
                continue;
            }
            let Some(source) = self.search_source(id) else {
                if self.searches.remove(&id).is_some() {
                    if self.active_search == Some(id) {
                        self.active_search = None;
                    }
                    self.scene_painter.invalidate(id);
                }
                continue;
            };
            let offset = self.search_selection_offset(id);
            let Some(session) = self.searches.get_mut(&id) else {
                continue;
            };
            if session.source == source {
                continue;
            }
            let anchor = session
                .current
                .and_then(|index| session.matches.get(index))
                .map(|matched| matched.start());
            let matches = session.query.find(&source);
            let current = if matches.is_empty() {
                None
            } else {
                match (session.current, anchor) {
                    (Some(_), Some(anchor)) => matches
                        .iter()
                        .position(|matched| matched.start() >= anchor)
                        .or_else(|| matches.len().checked_sub(1)),
                    (Some(index), None) => Some(index.min(matches.len() - 1)),
                    (None, _) => matches
                        .iter()
                        .position(|matched| matched.start() >= offset)
                        .or(Some(0)),
                }
            };
            session.source = source;
            session.matches = matches;
            session.current = current;
            self.scene_painter.invalidate(id);
        }
    }

    pub(crate) fn search_highlights(&self) -> HashMap<NodeId, SearchHighlight> {
        self.searches
            .iter()
            .map(|(id, session)| {
                (
                    *id,
                    SearchHighlight {
                        matches: session.matches.clone(),
                        current: session.current,
                    },
                )
            })
            .collect()
    }

    fn search_source(&self, node: NodeId) -> Option<String> {
        if !self.document.contains(node) {
            return None;
        }
        let role = self.document.node(node).role();
        if !role.is_text_input() || role.is_password() {
            return None;
        }
        if self.is_rich_node(node) {
            let document = self
                .rich_editors
                .get(&node)
                .map(RichTextEditor::document)
                .or_else(|| {
                    self.resolved
                        .get(&node)
                        .and_then(|resolved| resolved.document.as_ref())
                })?;
            return Some(spes_text::rich_semantic_text(document));
        }
        if let Some(editor) = self.editors.get(&node) {
            return Some(editor.content().to_string());
        }
        self.resolved
            .get(&node)
            .and_then(|resolved| resolved.text.clone())
    }

    fn search_selection_offset(&self, node: NodeId) -> usize {
        if self.is_rich_node(node) {
            return self.rich_editors.get(&node).map_or(0, |editor| {
                let (anchor, focus) = editor.selection_plain_offsets();
                anchor.min(focus)
            });
        }
        self.editors.get(&node).map_or(0, |editor| {
            let (anchor, focus) = editor.selection_offsets();
            anchor.min(focus)
        })
    }

    fn selection_matches(&self, node: NodeId, matched: TextSearchMatch) -> bool {
        let (anchor, focus) = if self.is_rich_node(node) {
            self.rich_editors
                .get(&node)
                .map_or((0, 0), |editor| editor.selection_plain_offsets())
        } else {
            self.editors
                .get(&node)
                .map_or((0, 0), |editor| editor.selection_offsets())
        };
        anchor.min(focus) == matched.start() && anchor.max(focus) == matched.end()
    }

    fn assert_searchable_node(&self, node: NodeId) {
        assert!(
            self.document.contains(node),
            "the searched node {node:?} belongs to the document"
        );
        let role = self.document.node(node).role();
        assert!(
            role.is_text_input() && !role.is_password(),
            "search targets an editable text node other than a password input"
        );
    }

    pub fn set_search(&mut self, node: NodeId, query: Option<SearchQuery>) -> usize {
        self.with_resources(|ui, resources| ui.set_search_with(resources, node, query))
    }

    fn set_search_with(
        &mut self,
        resources: &mut UiResources,
        node: NodeId,
        query: Option<SearchQuery>,
    ) -> usize {
        self.update_with(resources);
        self.assert_searchable_node(node);
        let previous = self.searches.remove(&node);
        let Some(query) = query else {
            if previous.is_some() {
                if self.active_search == Some(node) {
                    self.active_search = None;
                }
                self.scene_painter.invalidate(node);
                self.paint_scene(resources);
                self.generation += 1;
            }
            return 0;
        };
        let source = self.search_source(node).unwrap_or_default();
        let offset = self.search_selection_offset(node);
        let matches = query.find(&source);
        let count = matches.len();
        let current = if matches.is_empty() {
            None
        } else {
            matches
                .iter()
                .position(|matched| matched.start() >= offset)
                .or(Some(0))
        };
        self.searches.insert(
            node,
            SearchSession {
                query,
                source,
                matches,
                current,
            },
        );
        self.active_search = Some(node);
        self.scene_painter.invalidate(node);
        self.paint_scene(resources);
        self.generation += 1;
        count
    }

    pub fn search_matches(&self, node: NodeId) -> &[TextSearchMatch] {
        self.searches
            .get(&node)
            .map_or(&[], |session| session.matches.as_slice())
    }

    pub fn search_current(&self, node: NodeId) -> Option<usize> {
        self.searches.get(&node).and_then(|session| session.current)
    }

    pub fn search_query(&self, node: NodeId) -> Option<&SearchQuery> {
        self.searches.get(&node).map(|session| &session.query)
    }

    pub fn find_next(&mut self, node: NodeId) -> Option<TextSearchMatch> {
        self.with_resources(|ui, resources| ui.find_search_with(resources, node, true))
    }

    pub fn find_previous(&mut self, node: NodeId) -> Option<TextSearchMatch> {
        self.with_resources(|ui, resources| ui.find_search_with(resources, node, false))
    }

    pub(crate) fn find_search_with(
        &mut self,
        resources: &mut UiResources,
        node: NodeId,
        forward: bool,
    ) -> Option<TextSearchMatch> {
        self.update_with(resources);
        if !self.document.contains(node) {
            return None;
        }
        self.assert_searchable_node(node);
        self.sync_search_sessions();
        let matches = self.searches.get(&node)?.matches.clone();
        if matches.is_empty() {
            return None;
        }
        let current = self.searches.get(&node)?.current;
        let selected_current = current
            .and_then(|index| matches.get(index).copied())
            .is_some_and(|matched| self.selection_matches(node, matched));
        let index = match (current, forward, selected_current) {
            (Some(index), _, true) if forward => (index + 1) % matches.len(),
            (Some(index), _, true) => (index + matches.len() - 1) % matches.len(),
            (Some(index), _, false) => index,
            (None, true, _) => 0,
            (None, false, _) => matches.len() - 1,
        };
        let matched = matches[index];
        self.searches
            .get_mut(&node)
            .expect("the search session exists")
            .current = Some(index);
        self.finish_edit_session();
        self.cancel_preedit_for(Some(node));
        if self.is_rich_node(node) {
            if !self.rich_editors.contains_key(&node) {
                let document = self
                    .resolved
                    .get(&node)
                    .and_then(|resolved| resolved.document.clone())?;
                self.rich_editors
                    .insert(node, RichTextEditor::new(document));
            }
            let editor = self.rich_editors.get_mut(&node)?;
            editor.set_selection_offsets(matched.start(), matched.end());
        } else {
            let editor = self.editors.get_mut(&node)?;
            editor.set_selection_offsets(matched.start(), matched.end());
        }
        self.scene_painter.invalidate(node);
        self.sync_editor_scroll_for(resources, node, true);
        self.scroll_into_view(resources, node);
        self.paint_scene(resources);
        self.generation += 1;
        Some(matched)
    }

    pub(crate) fn find_command_search_with(
        &mut self,
        resources: &mut UiResources,
        preferred: NodeId,
        forward: bool,
    ) -> bool {
        let target = if self.searches.contains_key(&preferred) {
            preferred
        } else {
            self.active_search
                .filter(|id| self.searches.contains_key(id))
                .unwrap_or(preferred)
        };
        self.find_search_with(resources, target, forward).is_some()
    }

    pub fn replace_search(&mut self, node: NodeId, replacement: &str) -> bool {
        self.with_resources(|ui, resources| ui.replace_search_with(resources, node, replacement))
    }

    fn replace_search_with(
        &mut self,
        resources: &mut UiResources,
        node: NodeId,
        replacement: &str,
    ) -> bool {
        self.update_with(resources);
        self.assert_searchable_node(node);
        if !self.is_editable_enabled(node) {
            return false;
        }
        self.sync_search_sessions();
        let matched = {
            let session = self.searches.get(&node);
            session
                .and_then(|session| session.current.and_then(|index| session.matches.get(index)))
                .copied()
        };
        let Some(matched) = matched else {
            return false;
        };
        let rich = self.is_rich_node(node);
        let replacement = if rich || self.is_multiline_node(node) {
            replacement.to_string()
        } else {
            sanitize_single_line(replacement)
        };
        self.finish_edit_session();
        self.cancel_preedit_for(Some(node));
        let changed = if rich {
            let Some(editor) = self.rich_editors.get_mut(&node) else {
                return false;
            };
            editor.set_selection_offsets(matched.start(), matched.end());
            if replacement.is_empty() {
                editor.backspace()
            } else {
                editor.insert_text(&replacement)
            }
        } else {
            let Some(editor) = self.editors.get_mut(&node) else {
                return false;
            };
            editor.set_selection_offsets(matched.start(), matched.end());
            if replacement.is_empty() {
                editor.backspace(&mut resources.text)
            } else {
                editor.insert(&replacement)
            }
        };
        if changed {
            if rich {
                self.commit_rich_editor_isolated(resources, node);
            } else {
                self.commit_editor_isolated(resources, node);
            }
        } else {
            self.refresh_editor_scene(resources);
        }
        changed
    }

    pub fn replace_all_search(&mut self, node: NodeId, replacement: &str) -> usize {
        self.with_resources(|ui, resources| {
            ui.replace_all_search_with(resources, node, replacement)
        })
    }

    fn replace_all_search_with(
        &mut self,
        resources: &mut UiResources,
        node: NodeId,
        replacement: &str,
    ) -> usize {
        self.update_with(resources);
        self.assert_searchable_node(node);
        if !self.is_editable_enabled(node) {
            return 0;
        }
        self.sync_search_sessions();
        let Some(matches) = self
            .searches
            .get(&node)
            .map(|session| session.matches.clone())
        else {
            return 0;
        };
        if matches.is_empty() {
            return 0;
        }
        let rich = self.is_rich_node(node);
        let replacement = if rich || self.is_multiline_node(node) {
            replacement.to_string()
        } else {
            sanitize_single_line(replacement)
        };
        self.finish_edit_session();
        self.cancel_preedit_for(Some(node));
        let mut changed = false;
        if rich {
            if !self.rich_editors.contains_key(&node) {
                let Some(document) = self
                    .resolved
                    .get(&node)
                    .and_then(|resolved| resolved.document.clone())
                else {
                    return 0;
                };
                self.rich_editors
                    .insert(node, RichTextEditor::new(document));
            }
            let editor = self
                .rich_editors
                .get_mut(&node)
                .expect("the rich editor exists");
            for matched in matches.iter().rev() {
                editor.set_selection_offsets(matched.start(), matched.end());
                changed |= if replacement.is_empty() {
                    editor.backspace()
                } else {
                    editor.insert_text(&replacement)
                };
            }
        } else {
            let Some(editor) = self.editors.get_mut(&node) else {
                return 0;
            };
            for matched in matches.iter().rev() {
                editor.set_selection_offsets(matched.start(), matched.end());
                changed |= if replacement.is_empty() {
                    editor.backspace(&mut resources.text)
                } else {
                    editor.insert(&replacement)
                };
            }
        }
        if changed {
            if rich {
                self.commit_rich_editor_isolated(resources, node);
            } else {
                self.commit_editor_isolated(resources, node);
            }
        } else {
            self.refresh_editor_scene(resources);
        }
        matches.len()
    }
}

#[cfg(test)]
mod tests {
    use crate::{Key, KeyInput, KeyState, Ui, UiEvent};
    use spes_data::Path;
    use spes_geometry::Size;
    use spes_text::SearchQuery;

    const PLAIN: &str = r##"
        [data]
        note = "teh world teh"

        [actions]
        select_note = { set = { path = "selected", value = true } }

        [keymap]
        "F3" = "find_next"
        "Shift+F3" = "find_previous"

        [ui]
        width = 360
        height = 220
        direction = "column"

        [[ui.children]]
        name = "editor"
        role = "multiline_text_input"
        text = "{note}"
        focusable = true
        width = 320
        height = 120
        search_highlight_color = "#00ff00"
        search_highlight_current_color = "#ff0000"
    "##;

    fn highlight_colors(ui: &Ui) -> Vec<[f32; 4]> {
        ui.scene()
            .instances()
            .iter()
            .filter(|instance| instance.kind == spes_paint::KIND_RECT)
            .map(|instance| instance.color)
            .filter(|color| color[0] > 0.9 || color[1] > 0.9)
            .collect()
    }

    #[test]
    fn plain_search_highlights_navigates_replaces_and_undoes_as_one_step() {
        let mut ui = Ui::from_toml(PLAIN, Size::new(360.0, 220.0));
        let editor = ui.document().find("editor").unwrap();
        assert_eq!(ui.set_search(editor, Some(SearchQuery::literal("teh"))), 2);
        assert_eq!(ui.search_matches(editor).len(), 2);
        assert_eq!(ui.search_current(editor), Some(0));
        let colors = highlight_colors(&ui);
        assert!(colors.len() >= 2, "{colors:?}");
        assert!(colors.iter().any(|color| color[0] > 0.9 && color[1] < 0.1));
        assert!(colors.iter().any(|color| color[1] > 0.9 && color[0] < 0.1));

        let first = ui.find_next(editor).unwrap();
        assert_eq!((first.start(), first.end()), (0, 3));
        let second = ui.find_next(editor).unwrap();
        assert_eq!((second.start(), second.end()), (10, 13));
        assert_eq!(ui.search_current(editor), Some(1));
        let wrapped = ui.find_next(editor).unwrap();
        assert_eq!((wrapped.start(), wrapped.end()), (0, 3));
        let previous = ui.find_previous(editor).unwrap();
        assert_eq!((previous.start(), previous.end()), (10, 13));

        let _ = ui.take_events();
        assert!(ui.replace_search(editor, "the"));
        assert_eq!(
            ui.store().expect(&Path::parse("note")).as_text(),
            "teh world the"
        );
        assert!(
            ui.take_events()
                .iter()
                .any(|event| matches!(event, UiEvent::TextChanged { node, .. } if *node == editor))
        );

        assert_eq!(ui.set_search(editor, Some(SearchQuery::literal("teh"))), 1);
        assert_eq!(ui.replace_all_search(editor, "the"), 1);
        assert_eq!(
            ui.store().expect(&Path::parse("note")).as_text(),
            "the world the"
        );
        let undo = ui.undo();
        assert!(undo);
        assert_eq!(
            ui.store().expect(&Path::parse("note")).as_text(),
            "teh world the"
        );
        assert!(ui.redo());
        assert_eq!(
            ui.store().expect(&Path::parse("note")).as_text(),
            "the world the"
        );

        assert_eq!(
            ui.set_search(editor, Some(SearchQuery::literal("world"))),
            1
        );
        assert_eq!(ui.replace_all_search(editor, ""), 1);
        assert_eq!(
            ui.store().expect(&Path::parse("note")).as_text(),
            "the  the"
        );
        assert!(ui.undo());
        assert_eq!(
            ui.store().expect(&Path::parse("note")).as_text(),
            "the world the"
        );
        assert_eq!(ui.set_search(editor, None), 0);
        assert!(ui.searches.is_empty());
    }

    #[test]
    fn find_commands_cycle_through_the_active_search() {
        let mut ui = Ui::from_toml(PLAIN, Size::new(360.0, 220.0));
        let editor = ui.document().find("editor").unwrap();
        assert_eq!(ui.set_search(editor, Some(SearchQuery::literal("teh"))), 2);
        ui.set_focus(Some(editor));
        ui.key(KeyInput::new(
            Key::Named(crate::NamedKey::Function(3)),
            KeyState::Pressed,
        ));
        assert_eq!(ui.search_current(editor), Some(0));
        ui.key(KeyInput::new(
            Key::Named(crate::NamedKey::Function(3)),
            KeyState::Pressed,
        ));
        assert_eq!(ui.search_current(editor), Some(1));
        ui.key(
            KeyInput::new(Key::Named(crate::NamedKey::Function(3)), KeyState::Pressed)
                .with_modifiers(crate::Modifiers {
                    shift: true,
                    ..crate::Modifiers::default()
                }),
        );
        assert_eq!(ui.search_current(editor), Some(0));
    }

    #[test]
    fn rich_search_spans_blocks_highlights_and_replaces_all() {
        let source = r##"
            [data.note]
            blocks = [
                { kind = "paragraph", runs = [{ text = "alpha " }, { text = "beta", font_weight = 700 }] },
                { kind = "paragraph", runs = [{ text = "beta gamma beta" }] },
            ]

            [ui]
            width = 360
            height = 240
            direction = "column"

            [[ui.children]]
            name = "editor"
            role = "multiline_text_input"
            text = "{note}"
            width = 320
            height = 180
            search_highlight_color = "#00ff00"
            search_highlight_current_color = "#ff0000"
        "##;
        let mut ui = Ui::from_toml(source, Size::new(360.0, 240.0));
        let editor = ui.document().find("editor").unwrap();
        assert_eq!(ui.set_search(editor, Some(SearchQuery::literal("beta"))), 3);
        let colors = highlight_colors(&ui);
        assert!(colors.iter().any(|color| color[0] > 0.9 && color[1] < 0.1));
        assert!(colors.iter().any(|color| color[1] > 0.9 && color[0] < 0.1));
        assert_eq!(ui.replace_all_search(editor, "delta"), 3);
        let document = ui
            .store()
            .expect(&Path::parse("note"))
            .as_document()
            .clone();
        assert_eq!(document.plain_text(), "alpha delta\ndelta gamma delta");
        assert!(ui.undo());
        let document = ui
            .store()
            .expect(&Path::parse("note"))
            .as_document()
            .clone();
        assert_eq!(document.plain_text(), "alpha beta\nbeta gamma beta");
    }
}
