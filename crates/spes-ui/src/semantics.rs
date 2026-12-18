use spes_document::{Display, Document, NodeId, NodeKind, ResolvedNode, Role};
use spes_geometry::Rect;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SemanticAction {
    Click,
    Focus,
    Blur,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SemanticsNode {
    pub id: NodeId,
    pub parent: Option<NodeId>,
    pub role: Role,
    pub label: Option<String>,
    pub bounds: Rect,
    pub hidden: bool,
    pub disabled: bool,
    pub focusable: bool,
    pub focused: bool,
    pub clickable: bool,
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
    rects: &'a HashMap<NodeId, Rect>,
    focused: Option<NodeId>,
    nodes: Vec<SemanticsNode>,
}

pub fn build(
    document: &Document,
    resolved: &HashMap<NodeId, ResolvedNode>,
    rects: &HashMap<NodeId, Rect>,
    focused: Option<NodeId>,
) -> Semantics {
    let mut builder = Builder {
        document,
        resolved,
        rects,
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
        let label = value.label.clone().or_else(|| match node.kind() {
            NodeKind::Text => value.text.clone(),
            NodeKind::Container => {
                let mut text = String::new();
                self.collect_text(id, &mut text);
                (!text.is_empty()).then_some(text)
            }
        });
        let bounds = *self
            .rects
            .get(&id)
            .unwrap_or_else(|| panic!("semantic node {id:?} has a layout rect"));
        self.nodes.push(SemanticsNode {
            id,
            parent,
            role: node.role(),
            label,
            bounds,
            hidden,
            disabled: value.disabled,
            focusable: node.focusable(),
            focused: self.focused == Some(id),
            clickable: value.style.pointer && !value.disabled,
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
