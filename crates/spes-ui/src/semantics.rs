use crate::scroll::ScrollState;
use spes_document::{
    Display, Document, LiveRegion, NodeId, NodeKind, Overflow, ResolvedNode, Role, TextDirection,
};
use spes_geometry::{Point, Rect, Size};
use spes_layout::LayoutEngine;
use spes_text::TextEditor;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SemanticsTextSelection {
    pub anchor: usize,
    pub focus: usize,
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
    SetTextSelection { anchor: usize, focus: usize },
    ReplaceSelectedText(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct SemanticsNode {
    pub id: NodeId,
    pub parent: Option<NodeId>,
    pub role: Role,
    pub label: Option<String>,
    pub value: Option<String>,
    pub description: Option<String>,
    pub placeholder: Option<String>,
    pub text_selection: Option<SemanticsTextSelection>,
    pub text_direction: TextDirection,
    pub bounds: Rect,
    pub hidden: bool,
    pub disabled: bool,
    pub invalid: bool,
    pub validation_error: Option<String>,
    pub required: bool,
    pub read_only: bool,
    pub checked: Option<bool>,
    pub selected: Option<bool>,
    pub expanded: Option<bool>,
    pub has_popup: bool,
    pub popup_for: Option<NodeId>,
    pub access_key: Option<String>,
    pub keyboard_shortcut: Option<String>,
    pub context_menu: bool,
    pub live: LiveRegion,
    pub focusable: bool,
    pub focused: bool,
    pub clickable: bool,
    pub editable: bool,
    pub scrollable: bool,
    pub scroll: Point,
    pub scroll_limit: Size,
    pub children: Vec<NodeId>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Semantics {
    pub root: NodeId,
    pub focus: Option<NodeId>,
    pub nodes: Vec<SemanticsNode>,
}

struct Builder<'a> {
    document: &'a Document,
    resolved: &'a HashMap<NodeId, ResolvedNode>,
    layout: &'a LayoutEngine,
    scrolls: &'a HashMap<NodeId, ScrollState>,
    editors: &'a HashMap<NodeId, TextEditor>,
    focused: Option<NodeId>,
    nodes: Vec<SemanticsNode>,
}

pub fn build(
    document: &Document,
    resolved: &HashMap<NodeId, ResolvedNode>,
    layout: &LayoutEngine,
    focused: Option<NodeId>,
    scrolls: &HashMap<NodeId, ScrollState>,
    editors: &HashMap<NodeId, TextEditor>,
) -> Semantics {
    let mut builder = Builder {
        document,
        resolved,
        layout,
        scrolls,
        editors,
        focused,
        nodes: Vec::new(),
    };
    let root = builder
        .visit(document.root(), None, true)
        .expect("the root is always part of the semantics tree");
    Semantics {
        root,
        focus: focused,
        nodes: builder.nodes,
    }
}

impl Builder<'_> {
    fn visit(&mut self, id: NodeId, parent: Option<NodeId>, is_root: bool) -> Option<NodeId> {
        let node = self.document.node(id);
        let value = self
            .resolved
            .get(&id)
            .unwrap_or_else(|| panic!("semantic node {id:?} is resolved"));
        let hidden = !value.visible || value.style.display == Display::None;
        if hidden && !is_root {
            return None;
        }
        let mut children = Vec::new();
        if !hidden {
            for child in node.children() {
                if let Some(child_id) = self.visit(*child, Some(id), false) {
                    children.push(child_id);
                }
            }
        }
        let role = node.role();
        let editable = role.is_text_input();
        let value_bearing = matches!(
            role,
            Role::Slider | Role::SpinButton | Role::Progress | Role::Meter
        );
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
        let node_value = if editable {
            Some(editor.map_or_else(
                || value.text.clone().unwrap_or_default(),
                |editor| editor.content().to_string(),
            ))
        } else if value_bearing {
            value.text.clone()
        } else {
            None
        };
        let text_selection = if editable {
            let (anchor, focus) = editor.map_or_else(
                || {
                    let end = node_value.as_deref().map_or(0, str::len);
                    (end, end)
                },
                TextEditor::selection_offsets,
            );
            Some(SemanticsTextSelection { anchor, focus })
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
        self.nodes.push(SemanticsNode {
            id,
            parent,
            role,
            label,
            value: node_value,
            description: value.description.clone(),
            placeholder: value.placeholder.clone(),
            text_selection,
            text_direction: value.style.text.direction,
            bounds,
            hidden,
            disabled: value.disabled,
            invalid: value.validation_error.is_some(),
            validation_error: value.validation_error.clone(),
            required: value.required,
            read_only: value.read_only,
            checked: value.checked,
            selected: value.selected,
            expanded: value.expanded,
            has_popup: node.has_popup(),
            popup_for: node.popup_for(),
            access_key: node.access_key().map(str::to_string),
            keyboard_shortcut: node.keyboard_shortcut().map(str::to_string),
            context_menu: node.context_menu().is_some() && !value.disabled,
            live: value.live,
            focusable: node.focusable() || editable,
            focused: self.focused == Some(id),
            clickable: (value.style.pointer || editable) && !value.disabled,
            editable,
            scrollable,
            scroll: scroll_state.map_or(Point::ZERO, |state| state.offset),
            scroll_limit: scroll_state.map_or(Size::ZERO, |state| state.limit),
            children,
        });
        Some(id)
    }

    fn collect_text(&self, id: NodeId, output: &mut String) {
        let node = self.document.node(id);
        let value = self
            .resolved
            .get(&id)
            .unwrap_or_else(|| panic!("text node {id:?} is resolved"));
        if !value.visible {
            return;
        }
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
        for child in node.children() {
            self.collect_text(*child, output);
        }
    }
}
