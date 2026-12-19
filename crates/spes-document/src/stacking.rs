use crate::document::Document;
use crate::node::{NodeId, ResolvedNode};
use crate::style::{BlendMode, Display, Position, Style};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaintStep {
    Enter(NodeId),
    Exit(NodeId),
}

pub fn forms_stacking_context(style: &Style) -> bool {
    style.z_index.is_some()
        || style.position == Position::Fixed
        || style.translate_x != 0.0
        || style.translate_y != 0.0
        || style.rotate != 0.0
        || style.scale_x != 1.0
        || style.scale_y != 1.0
        || style.opacity < 1.0
        || style.blur > 0.0
        || style.backdrop_blur > 0.0
        || !style.filter.is_identity()
        || !style.backdrop_filter.is_identity()
        || style.blend_mode != BlendMode::Normal
}

pub fn paint_steps(
    document: &Document,
    resolved: &HashMap<NodeId, ResolvedNode>,
) -> Vec<PaintStep> {
    let mut preorder = Vec::new();
    ordered_preorder(document, resolved, document.root(), &mut preorder);
    let rank: HashMap<NodeId, usize> = preorder
        .iter()
        .enumerate()
        .map(|(index, id)| (*id, index))
        .collect();
    let top_layer: HashSet<NodeId> = document
        .preorder()
        .into_iter()
        .filter(|id| *id != document.root() && document.node(*id).popover().is_some())
        .collect();
    let mut planner = Planner {
        document,
        resolved,
        rank,
        root: document.root(),
        top_layer,
        steps: Vec::new(),
    };
    planner.plan();
    planner.steps
}

pub fn paint_order(document: &Document, resolved: &HashMap<NodeId, ResolvedNode>) -> Vec<NodeId> {
    paint_steps(document, resolved)
        .into_iter()
        .filter_map(|step| match step {
            PaintStep::Enter(id) => Some(id),
            PaintStep::Exit(_) => None,
        })
        .collect()
}

fn ordered_children(
    document: &Document,
    resolved: &HashMap<NodeId, ResolvedNode>,
    id: NodeId,
) -> Vec<NodeId> {
    let mut children = document.node(id).children().to_vec();
    let reorder = resolved
        .get(&id)
        .is_some_and(|resolved| matches!(resolved.style.display, Display::Flex | Display::Grid));
    if reorder {
        children.sort_by_key(|child| {
            resolved
                .get(child)
                .map_or(0, |resolved| resolved.style.order)
        });
    }
    children
}

fn ordered_preorder(
    document: &Document,
    resolved: &HashMap<NodeId, ResolvedNode>,
    id: NodeId,
    output: &mut Vec<NodeId>,
) {
    output.push(id);
    for child in ordered_children(document, resolved, id) {
        ordered_preorder(document, resolved, child, output);
    }
}

struct Planner<'a> {
    document: &'a Document,
    resolved: &'a HashMap<NodeId, ResolvedNode>,
    rank: HashMap<NodeId, usize>,
    root: NodeId,
    top_layer: HashSet<NodeId>,
    steps: Vec<PaintStep>,
}

impl Planner<'_> {
    fn plan(&mut self) {
        if !self.visible_path(self.root) {
            return;
        }
        self.emit_context(self.root);
    }

    fn visible(&self, id: NodeId) -> bool {
        self.resolved
            .get(&id)
            .is_some_and(|resolved| resolved.visible && resolved.style.display != Display::None)
    }

    fn visible_path(&self, id: NodeId) -> bool {
        let mut current = Some(id);
        while let Some(candidate) = current {
            if !self.visible(candidate) {
                return false;
            }
            current = self.document.node(candidate).parent();
        }
        true
    }

    fn is_top(&self, id: NodeId) -> bool {
        self.top_layer.contains(&id)
    }

    fn is_context(&self, id: NodeId) -> bool {
        if id == self.root {
            return true;
        }
        self.resolved
            .get(&id)
            .is_some_and(|resolved| forms_stacking_context(&resolved.style))
    }

    fn z_index(&self, id: NodeId) -> i32 {
        self.resolved
            .get(&id)
            .and_then(|resolved| resolved.style.z_index)
            .unwrap_or(0)
    }

    fn collect_contexts(&mut self, id: NodeId, output: &mut Vec<(i32, usize, NodeId)>) {
        if !self.visible(id) || self.is_top(id) {
            return;
        }
        if self.is_context(id) {
            let rank = self.rank[&id];
            output.push((self.z_index(id), rank, id));
            return;
        }
        for child in ordered_children(self.document, self.resolved, id) {
            self.collect_contexts(child, output);
        }
    }

    fn emit_context(&mut self, id: NodeId) {
        self.steps.push(PaintStep::Enter(id));
        let mut contexts = Vec::new();
        for child in ordered_children(self.document, self.resolved, id) {
            self.collect_contexts(child, &mut contexts);
        }
        if id == self.root {
            for top in &self.top_layer {
                if self.visible_path(*top) {
                    contexts.push((self.z_index(*top), self.rank[top], *top));
                }
            }
        }
        let mut negative: Vec<(i32, usize, NodeId)> = contexts
            .iter()
            .copied()
            .filter(|(z, _, _)| *z < 0)
            .collect();
        negative.sort_by_key(|(z, rank, _)| (*z, *rank));
        for (_, _, child) in negative {
            self.emit_context(child);
        }
        self.emit_normal_children(id);
        let mut positive: Vec<(i32, usize, NodeId)> =
            contexts.into_iter().filter(|(z, _, _)| *z > 0).collect();
        positive.sort_by_key(|(z, rank, _)| (*z, *rank));
        for (_, _, child) in positive {
            self.emit_context(child);
        }
        self.steps.push(PaintStep::Exit(id));
    }

    fn emit_normal_children(&mut self, id: NodeId) {
        let children = ordered_children(self.document, self.resolved, id);
        for child in children {
            if !self.visible(child) || self.is_top(child) {
                continue;
            }
            if self.is_context(child) {
                if self.z_index(child) == 0 {
                    self.emit_context(child);
                }
                continue;
            }
            self.steps.push(PaintStep::Enter(child));
            self.emit_normal_children(child);
            self.steps.push(PaintStep::Exit(child));
        }
    }
}
