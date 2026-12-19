use spes_color::ColorScheme;
use spes_document::{
    Align as DocumentAlign, AlignContent as DocumentAlignContent, AlignSelf as DocumentAlignSelf,
    AnchorFunction, AnchorLength, AnchorSide, AnchorSize, AnchorSizeFunction,
    BoxSizing as DocumentBoxSizing, Clear as DocumentClear, Dimension as DocumentDimension,
    Direction as DocumentDirection, Display as DocumentDisplay, Document,
    FieldSizing as DocumentFieldSizing, FlexWrap as DocumentFlexWrap, Float as DocumentFloat,
    FontStretch, FontStyle, GridAutoFlow as DocumentGridAutoFlow,
    GridAxisPlacement as DocumentGridAxisPlacement, GridPlacement as DocumentGridPlacement,
    GridRepeat, GridTemplateAreas as DocumentGridTemplateAreas, GridTrack, GridTrackBreadth,
    Insets as DocumentInsets, Justify as DocumentJustify, LineBreak as DocumentLineBreak, NodeId,
    NodeKind, Overflow as DocumentOverflow, OverflowWrap as DocumentOverflowWrap,
    Position as DocumentPosition, PositionArea, PositionAreaAxis, PositionTryFallback,
    PositionTryTactic, ResolvedNode, StuckState, Style, TextAlign, TextDirection, TextStyle,
    TextStylePatch, TextWrap, TryTactic, UnderlineStyle, WordBreak as DocumentWordBreak,
};
use spes_geometry::{Edges, LengthPercentage as CssLength, Point, Rect, Size, Transform};
use spes_text::{TextEngine, TextFormat, TextOverflow};
use std::collections::{HashMap, HashSet};
use taffy::TaffyTree;
use taffy::geometry::{
    Line as TaffyLine, Point as TaffyPoint, Rect as TaffyRect, Size as TaffySize,
};
use taffy::style::{
    AlignContent as TaffyAlignContent, AlignItems as TaffyAlignItems, AvailableSpace,
    BoxSizing as TaffyBoxSizing, Clear as TaffyClear, Dimension, Direction as TaffyDirection,
    Display, FlexDirection, FlexWrap as TaffyFlexWrap, Float as TaffyFloat,
    GridAutoFlow as TaffyGridAutoFlow, GridPlacement as TaffyGridPlacement,
    GridTemplateArea as TaffyGridTemplateArea, GridTemplateAreas as TaffyGridTemplateAreas,
    GridTemplateComponent, GridTemplateRepetition, LengthPercentage as TaffyLengthPercentage,
    LengthPercentageAuto, MaxTrackSizingFunction, MinTrackSizingFunction, Overflow, Position,
    RepetitionCount, Style as TaffyStyle, TrackSizingFunction,
};
use taffy::tree::DetailedLayoutInfo;

pub struct LayoutEngine {
    tree: TaffyTree<NodeId>,
    nodes: HashMap<NodeId, taffy::NodeId>,
    styles: HashMap<NodeId, TaffyStyle>,
    local_rects: HashMap<NodeId, Rect>,
    local_overrides: HashMap<NodeId, Rect>,
    layout_box_changes: HashMap<NodeId, (Rect, Rect)>,
    display_dirty: HashSet<NodeId>,
    rects: HashMap<NodeId, Rect>,
    transforms: HashMap<NodeId, Transform>,
    visual_bounds: HashMap<NodeId, Rect>,
    effect_bounds: HashMap<NodeId, Rect>,
    subtree_bounds: HashMap<NodeId, Rect>,
    transform_specs: HashMap<NodeId, StyleTransform>,
    meta: HashMap<NodeId, LayoutMeta>,
    orders: HashMap<NodeId, i32>,
    sticky_states: HashMap<NodeId, StuckState>,
    transform_dirty: HashSet<NodeId>,
    scroll_offsets: HashMap<NodeId, Point>,
    scroll_ranges: HashMap<NodeId, Size>,
    scroll_nodes: HashSet<NodeId>,
    scroll_dirty: HashSet<NodeId>,
    dirty_roots: HashSet<NodeId>,
    measure_widths: HashMap<NodeId, Option<f32>>,
    changed_rects: HashSet<NodeId>,
    scroll_range_changed: HashSet<NodeId>,
    viewport: Size,
    built: bool,
    color_scheme: ColorScheme,
    root: Option<NodeId>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct StyleTransform {
    translate_x: f32,
    translate_y: f32,
    rotate: f32,
    scale_x: f32,
    scale_y: f32,
    skew_x: f32,
    skew_y: f32,
    origin_x: DocumentDimension,
    origin_y: DocumentDimension,
}

impl StyleTransform {
    fn of(style: &Style) -> Self {
        Self {
            translate_x: style.translate_x,
            translate_y: style.translate_y,
            rotate: style.rotate,
            scale_x: style.scale_x,
            scale_y: style.scale_y,
            skew_x: style.skew_x,
            skew_y: style.skew_y,
            origin_x: style.transform_origin_x,
            origin_y: style.transform_origin_y,
        }
    }

    fn local(self, rect: Rect) -> Transform {
        assert!(
            self.translate_x.is_finite()
                && self.translate_y.is_finite()
                && self.rotate.is_finite()
                && self.scale_x.is_finite()
                && self.scale_y.is_finite()
                && self.skew_x.is_finite()
                && self.skew_y.is_finite()
                && self.scale_x > 0.0
                && self.scale_y > 0.0,
            "a transform has finite values and positive scale"
        );
        let origin_x = rect.origin.x
            + match self.origin_x {
                DocumentDimension::Length(value) => value,
                DocumentDimension::Percent(value) => rect.size.width * value / 100.0,
                DocumentDimension::Auto
                | DocumentDimension::MinContent
                | DocumentDimension::MaxContent
                | DocumentDimension::FitContent
                | DocumentDimension::FitContentPx(_)
                | DocumentDimension::FitContentPercent(_)
                | DocumentDimension::Stretch
                | DocumentDimension::Content => {
                    panic!("a transform origin is a length or percentage")
                }
            };
        let origin_y = rect.origin.y
            + match self.origin_y {
                DocumentDimension::Length(value) => value,
                DocumentDimension::Percent(value) => rect.size.height * value / 100.0,
                DocumentDimension::Auto
                | DocumentDimension::MinContent
                | DocumentDimension::MaxContent
                | DocumentDimension::FitContent
                | DocumentDimension::FitContentPx(_)
                | DocumentDimension::FitContentPercent(_)
                | DocumentDimension::Stretch
                | DocumentDimension::Content => {
                    panic!("a transform origin is a length or percentage")
                }
            };
        Transform::translation(self.translate_x, self.translate_y)
            * Transform::translation(origin_x, origin_y)
            * Transform::rotation(self.rotate)
            * Transform::scale(self.scale_x, self.scale_y)
            * Transform::skew(self.skew_x, self.skew_y)
            * Transform::translation(-origin_x, -origin_y)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct LayoutMeta {
    position: DocumentPosition,
    inset: DocumentInsets,
    border: Edges,
    content_insets: Edges,
}

impl LayoutMeta {
    fn of(style: &Style) -> Self {
        Self {
            position: style.position,
            inset: style.inset,
            border: style.border_width,
            content_insets: Edges::new(
                style.border_width.top + style.padding.top,
                style.border_width.right + style.padding.right,
                style.border_width.bottom + style.padding.bottom,
                style.border_width.left + style.padding.left,
            ),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct StickyScope {
    viewport: Rect,
}

fn scroll_scope(rect: Rect, meta: &LayoutMeta) -> StickyScope {
    StickyScope {
        viewport: rect.inset(meta.border),
    }
}

fn child_block(is_scroll: bool, rect: Rect, meta: &LayoutMeta, offset: Point, range: Size) -> Rect {
    if is_scroll {
        let viewport = rect.inset(meta.border);
        Rect::new(
            viewport.origin.x - offset.x,
            viewport.origin.y - offset.y,
            viewport.size.width + range.width,
            viewport.size.height + range.height,
        )
    } else {
        rect.inset(meta.content_insets)
    }
}

fn sticky_inset(value: DocumentDimension, extent: f32) -> Option<f32> {
    match value {
        DocumentDimension::Auto
        | DocumentDimension::MinContent
        | DocumentDimension::MaxContent
        | DocumentDimension::FitContent
        | DocumentDimension::FitContentPx(_)
        | DocumentDimension::FitContentPercent(_)
        | DocumentDimension::Stretch
        | DocumentDimension::Content => None,
        DocumentDimension::Length(length) => Some(length),
        DocumentDimension::Percent(percent) => Some(percent / 100.0 * extent),
    }
}

fn sticky_axis_shift(
    base: Rect,
    viewport: Rect,
    block: Rect,
    horizontal: bool,
    inset_start: Option<f32>,
    inset_end: Option<f32>,
) -> f32 {
    let (base_start, base_size) = if horizontal {
        (base.origin.x, base.size.width)
    } else {
        (base.origin.y, base.size.height)
    };
    let (viewport_start, viewport_size) = if horizontal {
        (viewport.origin.x, viewport.size.width)
    } else {
        (viewport.origin.y, viewport.size.height)
    };
    let (block_start, block_size) = if horizontal {
        (block.origin.x, block.size.width)
    } else {
        (block.origin.y, block.size.height)
    };
    let base_end = base_start + base_size;
    let start_shift = inset_start
        .map(|inset| (viewport_start + inset - base_start).max(0.0))
        .unwrap_or(0.0);
    let end_shift = inset_end
        .map(|inset| (viewport_start + viewport_size - inset - base_end).min(0.0))
        .unwrap_or(0.0);
    let mut shift = if start_shift > 0.0 {
        start_shift
    } else {
        end_shift
    };
    let min_shift = block_start - base_start;
    let max_shift = block_start + block_size - base_end;
    if min_shift <= max_shift {
        shift = shift.clamp(min_shift, max_shift);
    }
    shift
}

fn sticky_shift(meta: &LayoutMeta, base: Rect, block: Rect, scope: &StickyScope) -> Point {
    let viewport = scope.viewport;
    let top = sticky_inset(meta.inset.top, viewport.size.height);
    let bottom = sticky_inset(meta.inset.bottom, viewport.size.height);
    let left = sticky_inset(meta.inset.left, viewport.size.width);
    let right = sticky_inset(meta.inset.right, viewport.size.width);
    Point::new(
        sticky_axis_shift(base, viewport, block, true, left, right),
        sticky_axis_shift(base, viewport, block, false, top, bottom),
    )
}

fn sticky_edges(meta: &LayoutMeta, scope: &StickyScope, shift: Point) -> StuckState {
    let viewport = scope.viewport;
    StuckState {
        top: sticky_inset(meta.inset.top, viewport.size.height).is_some() && shift.y > 0.0,
        right: sticky_inset(meta.inset.right, viewport.size.width).is_some() && shift.x < 0.0,
        bottom: sticky_inset(meta.inset.bottom, viewport.size.height).is_some() && shift.y < 0.0,
        left: sticky_inset(meta.inset.left, viewport.size.width).is_some() && shift.x > 0.0,
    }
}

fn effect_rect(rect: Rect, style: &Style) -> Rect {
    let shape = style.shape_rect(rect);
    if shape.is_empty() {
        return shape;
    }
    let mut bounds = shape;
    if style.path.is_some() {
        let width = style
            .border_width
            .top
            .max(style.border_width.right)
            .max(style.border_width.bottom)
            .max(style.border_width.left);
        if width > 0.0 {
            let margin = width * 2.0;
            bounds = Rect::new(
                shape.origin.x - margin,
                shape.origin.y - margin,
                shape.size.width + margin * 2.0,
                shape.size.height + margin * 2.0,
            );
        }
    }
    for shadow in &style.shadows {
        let spread = shadow.spread;
        let shadow_shape = Rect::new(
            shape.origin.x + shadow.x - spread,
            shape.origin.y + shadow.y - spread,
            shape.size.width + spread * 2.0,
            shape.size.height + spread * 2.0,
        );
        if shadow_shape.is_empty() {
            continue;
        }
        let padding = shadow.blur * 1.5 + 1.0;
        bounds = bounds.union(Rect::new(
            shadow_shape.origin.x - padding,
            shadow_shape.origin.y - padding,
            shadow_shape.size.width + padding * 2.0,
            shadow_shape.size.height + padding * 2.0,
        ));
    }
    bounds
}

fn expand_for_blur(rect: Rect, blur: f32) -> Rect {
    if blur <= 0.0 || rect.is_empty() {
        return rect;
    }
    let padding = blur * 3.0;
    Rect::new(
        rect.origin.x - padding,
        rect.origin.y - padding,
        rect.size.width + padding * 2.0,
        rect.size.height + padding * 2.0,
    )
}

impl Default for LayoutEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl LayoutEngine {
    pub fn new() -> Self {
        Self {
            tree: TaffyTree::new(),
            nodes: HashMap::new(),
            styles: HashMap::new(),
            local_rects: HashMap::new(),
            local_overrides: HashMap::new(),
            layout_box_changes: HashMap::new(),
            display_dirty: HashSet::new(),
            rects: HashMap::new(),
            transforms: HashMap::new(),
            visual_bounds: HashMap::new(),
            effect_bounds: HashMap::new(),
            subtree_bounds: HashMap::new(),
            transform_specs: HashMap::new(),
            meta: HashMap::new(),
            orders: HashMap::new(),
            sticky_states: HashMap::new(),
            transform_dirty: HashSet::new(),
            scroll_offsets: HashMap::new(),
            scroll_ranges: HashMap::new(),
            scroll_nodes: HashSet::new(),
            scroll_dirty: HashSet::new(),
            dirty_roots: HashSet::new(),
            measure_widths: HashMap::new(),
            changed_rects: HashSet::new(),
            scroll_range_changed: HashSet::new(),
            viewport: Size::ZERO,
            built: false,
            color_scheme: ColorScheme::Light,
            root: None,
        }
    }

    pub fn set_color_scheme(&mut self, scheme: ColorScheme) {
        if self.color_scheme == scheme {
            return;
        }
        self.color_scheme = scheme;
        if let Some(root) = self.root {
            self.dirty_roots.insert(root);
        }
    }

    pub fn take_changed_rects(&mut self) -> Vec<NodeId> {
        std::mem::take(&mut self.changed_rects)
            .into_iter()
            .collect()
    }

    pub fn take_scroll_range_changed(&mut self) -> Vec<NodeId> {
        std::mem::take(&mut self.scroll_range_changed)
            .into_iter()
            .collect()
    }

    pub fn rebuild(
        &mut self,
        document: &Document,
        resolved: &HashMap<NodeId, ResolvedNode>,
        text: &mut TextEngine,
        viewport: Size,
    ) -> &HashMap<NodeId, Rect> {
        self.tree = TaffyTree::new();
        self.nodes.clear();
        self.styles.clear();
        self.root = Some(document.root());
        self.local_rects.clear();
        self.local_overrides.clear();
        self.layout_box_changes.clear();
        self.display_dirty.clear();
        self.rects.clear();
        self.transforms.clear();
        self.visual_bounds.clear();
        self.effect_bounds.clear();
        self.subtree_bounds.clear();
        self.transform_specs.clear();
        self.meta.clear();
        self.orders.clear();
        self.sticky_states.clear();
        self.transform_dirty.clear();
        self.scroll_offsets.clear();
        self.scroll_ranges.clear();
        self.scroll_nodes.clear();
        self.scroll_dirty.clear();
        self.dirty_roots.clear();
        self.measure_widths.clear();
        self.changed_rects.clear();
        self.scroll_range_changed.clear();
        build_tree(
            &mut self.tree,
            document,
            resolved,
            document.root(),
            &mut self.nodes,
            &mut self.styles,
            &mut self.scroll_nodes,
        );
        for id in document.preorder() {
            let style = &resolved
                .get(&id)
                .unwrap_or_else(|| panic!("node {id:?} is resolved"))
                .style;
            self.transform_specs.insert(id, StyleTransform::of(style));
            self.meta.insert(id, LayoutMeta::of(style));
            self.orders.insert(id, style.order);
        }
        self.built = true;
        self.viewport = Size::ZERO;
        self.rects.clear();
        self.dirty_roots.insert(document.root());
        self.compute(document, resolved, text, viewport)
    }

    pub fn insert_node(
        &mut self,
        document: &Document,
        resolved: &HashMap<NodeId, ResolvedNode>,
        id: NodeId,
        parent: NodeId,
    ) {
        assert!(
            self.built,
            "the layout tree is built before incremental updates"
        );
        let resolved_node = resolved
            .get(&id)
            .unwrap_or_else(|| panic!("inserted node {id:?} is resolved"));
        let style = taffy_style(&resolved_node.style, resolved_node.visible);
        let taffy_id = self
            .tree
            .new_leaf_with_context(style.clone(), id)
            .expect("taffy accepts a leaf node");
        self.nodes.insert(id, taffy_id);
        self.styles.insert(id, style);
        self.transform_specs
            .insert(id, StyleTransform::of(&resolved_node.style));
        self.meta.insert(id, LayoutMeta::of(&resolved_node.style));
        self.orders.insert(id, resolved_node.style.order);
        self.local_overrides.remove(&id);
        self.layout_box_changes.remove(&id);
        self.display_dirty.remove(&id);
        self.transform_dirty.insert(id);
        if resolved_node.style.overflow == DocumentOverflow::Scroll {
            self.scroll_nodes.insert(id);
        }
        self.dirty_roots.insert(id);
        self.changed_rects.insert(id);
        self.sync_children(document, parent);
    }

    pub fn remove_subtree(&mut self, document: &Document, parent: NodeId, subtree: &[NodeId]) {
        assert!(
            self.built,
            "the layout tree is built before incremental updates"
        );
        let detached_out_of_flow = subtree.iter().any(|id| {
            self.styles.get(id).is_some_and(|style| {
                matches!(
                    style.position,
                    taffy::style::Position::Absolute | taffy::style::Position::Fixed
                )
            })
        });
        let parent_is_leaf = document.node(parent).children().is_empty();
        for id in subtree.iter().rev() {
            if let Some(taffy_id) = self.nodes.remove(id) {
                self.tree
                    .remove(taffy_id)
                    .expect("taffy removes a known node");
            }
            self.styles.remove(id);
            self.local_rects.remove(id);
            self.local_overrides.remove(id);
            self.layout_box_changes.remove(id);
            self.display_dirty.remove(id);
            self.rects.remove(id);
            self.transforms.remove(id);
            self.visual_bounds.remove(id);
            self.effect_bounds.remove(id);
            self.subtree_bounds.remove(id);
            self.transform_specs.remove(id);
            self.meta.remove(id);
            self.orders.remove(id);
            self.sticky_states.remove(id);
            self.transform_dirty.remove(id);
            self.scroll_offsets.remove(id);
            self.scroll_ranges.remove(id);
            self.scroll_nodes.remove(id);
            self.scroll_dirty.remove(id);
            self.dirty_roots.remove(id);
            self.measure_widths.remove(id);
            self.changed_rects.remove(id);
            self.scroll_range_changed.remove(id);
        }
        if detached_out_of_flow && parent_is_leaf {
            self.rebuild_tree(document);
        } else {
            self.transform_dirty.insert(parent);
            self.sync_children(document, parent);
        }
    }

    fn rebuild_tree(&mut self, document: &Document) {
        self.tree = TaffyTree::new();
        self.nodes.clear();
        for id in document.preorder() {
            let style = self
                .styles
                .get(&id)
                .unwrap_or_else(|| panic!("node {id:?} carries a taffy style"))
                .clone();
            let taffy_id = self
                .tree
                .new_leaf_with_context(style, id)
                .expect("taffy accepts a node during rebuild");
            self.nodes.insert(id, taffy_id);
        }
        for id in document.preorder() {
            self.sync_children(document, id);
        }
        self.dirty_roots.insert(document.root());
    }

    pub fn sync_children(&mut self, document: &Document, parent: NodeId) {
        let parent_taffy = self.nodes[&parent];
        let mut document_children = document.node(parent).children().to_vec();
        let reorder = self.styles.get(&parent).is_some_and(|style| {
            matches!(
                style.display,
                taffy::style::Display::Flex | taffy::style::Display::Grid
            )
        });
        if reorder {
            document_children.sort_by_key(|id| self.orders.get(id).copied().unwrap_or(0));
        }
        let children: Vec<taffy::NodeId> = document_children
            .iter()
            .filter_map(|child| self.nodes.get(child).copied())
            .collect();
        self.tree
            .set_children(parent_taffy, &children)
            .expect("taffy accepts the document children");
        self.dirty_roots.insert(parent);
    }

    pub fn resync_order(&mut self, document: &Document, id: NodeId) {
        if let Some(parent) = document.node(id).parent() {
            self.sync_children(document, parent);
        }
    }

    pub fn update_node(
        &mut self,
        resolved: &HashMap<NodeId, ResolvedNode>,
        id: NodeId,
        text_changed: bool,
    ) -> bool {
        assert!(
            self.built,
            "the layout tree is built before incremental updates"
        );
        let taffy_id = self.nodes[&id];
        let resolved_node = resolved
            .get(&id)
            .unwrap_or_else(|| panic!("updated node {id:?} is resolved"));
        let style = taffy_style(&resolved_node.style, resolved_node.visible);
        let mut changed = false;
        if self.styles.get(&id) != Some(&style) {
            self.tree
                .set_style(taffy_id, style.clone())
                .expect("taffy updates a known node style");
            self.styles.insert(id, style);
            if resolved_node.style.overflow == DocumentOverflow::Scroll {
                self.scroll_nodes.insert(id);
            } else {
                self.scroll_nodes.remove(&id);
                self.scroll_ranges.remove(&id);
            }
            changed = true;
        }
        if text_changed {
            self.tree
                .mark_dirty(taffy_id)
                .expect("taffy marks a known node dirty");
            changed = true;
        }
        let transform = StyleTransform::of(&resolved_node.style);
        if self.transform_specs.get(&id) != Some(&transform) {
            self.transform_specs.insert(id, transform);
            self.transform_dirty.insert(id);
        }
        let meta = LayoutMeta::of(&resolved_node.style);
        if self.meta.get(&id) != Some(&meta) {
            self.meta.insert(id, meta);
            changed = true;
        }
        if self.orders.get(&id) != Some(&resolved_node.style.order) {
            self.orders.insert(id, resolved_node.style.order);
            changed = true;
        }
        if changed {
            self.dirty_roots.insert(id);
        }
        changed
    }

    pub fn compute(
        &mut self,
        document: &Document,
        resolved: &HashMap<NodeId, ResolvedNode>,
        text: &mut TextEngine,
        viewport: Size,
    ) -> &HashMap<NodeId, Rect> {
        assert!(self.built, "the layout tree is built before computing");
        if self.viewport != viewport {
            self.viewport = viewport;
            self.dirty_roots.insert(document.root());
        }
        let root = document.root();
        let mut roots: Vec<NodeId> = self.dirty_roots.drain().collect();
        if roots.is_empty() {
            self.refresh_transforms(document, resolved);
            return &self.rects;
        }
        let has_anchors = resolved.values().any(|node| {
            !node.style.anchors.is_empty()
                || node.style.position_area.is_some()
                || !node.style.position_try_fallbacks.is_empty()
        });
        if has_anchors && !roots.contains(&root) {
            roots.push(root);
        }
        let full = roots.contains(&root) || self.local_rects.is_empty();
        let mut ancestors = HashSet::new();
        if !full {
            for id in &roots {
                let mut current = document.node(*id).parent();
                while let Some(parent) = current {
                    ancestors.insert(parent);
                    current = document.node(parent).parent();
                }
            }
        }
        let root_taffy = self.nodes[&root];
        if !full {
            let mut seen = HashSet::new();
            let mut requests = Vec::new();
            for dirty in &roots {
                for id in document.subtree(*dirty) {
                    if !seen.insert(id) || document.node(id).kind() != NodeKind::Text {
                        continue;
                    }
                    let Some(max_width) = self.measure_widths.get(&id).copied() else {
                        continue;
                    };
                    let Some(resolved_node) = resolved.get(&id) else {
                        continue;
                    };
                    if resolved_node.document.is_some() {
                        continue;
                    }
                    requests.push(shape_request(resolved_node, max_width));
                }
            }
            if !requests.is_empty() {
                text.prewarm(&requests);
            }
        }
        let mut measured_widths = HashMap::new();
        let available = TaffySize {
            width: AvailableSpace::Definite(viewport.width),
            height: AvailableSpace::Definite(viewport.height),
        };
        let subgrid_ids: Vec<NodeId> = document
            .preorder()
            .into_iter()
            .filter(|id| {
                self.nodes.contains_key(id)
                    && resolved.get(id).is_some_and(|resolved_node| {
                        resolved_node.style.grid_subgrid_columns
                            || resolved_node.style.grid_subgrid_rows
                    })
            })
            .collect();
        let anchor_ids: Vec<NodeId> = if has_anchors {
            document
                .preorder()
                .into_iter()
                .filter(|id| {
                    self.nodes.contains_key(id)
                        && resolved.get(id).is_some_and(|node| {
                            !node.style.anchors.is_empty()
                                || node.style.position_area.is_some()
                                || !node.style.position_try_fallbacks.is_empty()
                        })
                })
                .collect()
        } else {
            Vec::new()
        };
        {
            let mut pass = LayoutPass {
                document,
                resolved,
                text,
                viewport,
                color_scheme: self.color_scheme,
                measured_widths: &mut measured_widths,
            };
            let mut pending_style_change = false;
            for _ in 0..8 {
                pass.run(&mut self.tree, root_taffy, available);
                if subgrid_ids.is_empty() && anchor_ids.is_empty() {
                    pending_style_change = false;
                    break;
                }
                let mut updates = Vec::new();
                for id in &subgrid_ids {
                    if let Some(style) = subgrid_style(
                        document,
                        resolved,
                        &self.tree,
                        &self.nodes,
                        &self.styles,
                        *id,
                    ) {
                        let taffy_id = self.nodes[id];
                        if self
                            .tree
                            .style(taffy_id)
                            .is_ok_and(|current| current != &style)
                        {
                            updates.push((*id, style));
                        }
                    }
                }
                if !anchor_ids.is_empty() {
                    let world = anchor_world_rects(
                        document,
                        resolved,
                        &self.tree,
                        &self.nodes,
                        &self.scroll_offsets,
                        &self.scroll_nodes,
                    );
                    let viewport_rect = Rect::new(0.0, 0.0, viewport.width, viewport.height);
                    for id in &anchor_ids {
                        let base = self
                            .styles
                            .get(id)
                            .expect("an anchored node carries a base taffy style");
                        let style = resolve_anchor_style(
                            document,
                            resolved,
                            *id,
                            base,
                            &world,
                            viewport_rect,
                        );
                        let taffy_id = self.nodes[id];
                        if self
                            .tree
                            .style(taffy_id)
                            .is_ok_and(|current| current != &style)
                        {
                            updates.push((*id, style));
                        }
                    }
                }
                if updates.is_empty() {
                    pending_style_change = false;
                    break;
                }
                for (id, style) in updates {
                    self.tree
                        .set_style(self.nodes[&id], style)
                        .expect("the updated node is part of the layout tree");
                }
                pending_style_change = true;
            }
            if pending_style_change {
                pass.run(&mut self.tree, root_taffy, available);
            }
        }
        self.measure_widths.extend(measured_widths);
        let scroll_candidates: Vec<NodeId> = if full {
            self.scroll_nodes.iter().copied().collect()
        } else {
            roots
                .iter()
                .copied()
                .chain(ancestors.iter().copied())
                .filter(|id| self.scroll_nodes.contains(id))
                .collect()
        };
        for id in scroll_candidates {
            if let Some(taffy_id) = self.nodes.get(&id) {
                let layout = self
                    .tree
                    .layout(*taffy_id)
                    .expect("every document node has a taffy layout");
                let range = Size::new(layout.scroll_width(), layout.scroll_height());
                if self.scroll_ranges.get(&id) != Some(&range) {
                    self.scroll_ranges.insert(id, range);
                    self.scroll_range_changed.insert(id);
                }
            }
        }
        if full {
            let old_local = std::mem::take(&mut self.local_rects);
            self.rects.clear();
            self.sticky_states.clear();
            let mut walk = RectWalk {
                tree: &self.tree,
                mapping: &self.nodes,
                document,
                local: &mut self.local_rects,
                overrides: &self.local_overrides,
                world: &mut self.rects,
                sticky: &mut self.sticky_states,
                scroll_offsets: &self.scroll_offsets,
                scroll_ranges: &self.scroll_ranges,
                scroll_nodes: &self.scroll_nodes,
                meta: &self.meta,
            };
            walk.collect(root, Point::ZERO, None, None);
            if !old_local.is_empty() {
                for id in document.preorder() {
                    if let (Some(old), Some(new)) = (old_local.get(&id), self.local_rects.get(&id))
                        && old != new
                    {
                        self.layout_box_changes.insert(id, (*old, *new));
                    }
                }
            }
            self.transform_dirty.insert(root);
            self.refresh_transforms(document, resolved);
            return &self.rects;
        }
        let mut refresh: HashSet<NodeId> = roots.iter().copied().collect();
        roots.sort_by_key(|id| depth_of(document, *id));
        for parent in ancestors {
            let children: Vec<NodeId> = document.node(parent).children().to_vec();
            for child in children {
                let Some(taffy_id) = self.nodes.get(&child) else {
                    continue;
                };
                let layout = self
                    .tree
                    .layout(*taffy_id)
                    .expect("every document node has a taffy layout");
                let local = Rect::new(
                    layout.location.x,
                    layout.location.y,
                    layout.size.width,
                    layout.size.height,
                );
                if self.local_rects.get(&child) != Some(&local) {
                    refresh.insert(child);
                }
            }
        }
        if let Some(taffy_id) = self.nodes.get(&root) {
            let layout = self
                .tree
                .layout(*taffy_id)
                .expect("the root node has a taffy layout");
            let local = Rect::new(
                layout.location.x,
                layout.location.y,
                layout.size.width,
                layout.size.height,
            );
            if self.local_rects.get(&root) != Some(&local) {
                refresh.insert(root);
            }
        }
        let mut ordered: Vec<NodeId> = refresh.into_iter().collect();
        ordered.sort_by_key(|id| depth_of(document, *id));
        let mut covered = HashSet::new();
        for id in ordered {
            if covered.contains(&id) || !document.contains(id) || !self.nodes.contains_key(&id) {
                continue;
            }
            self.refresh_world_subtree(document, id, &mut covered);
        }
        self.refresh_transforms(document, resolved);
        &self.rects
    }

    pub fn refresh_transforms(
        &mut self,
        document: &Document,
        resolved: &HashMap<NodeId, ResolvedNode>,
    ) -> bool {
        if self.transform_dirty.is_empty() {
            return false;
        }
        let mut roots: Vec<NodeId> = self.transform_dirty.drain().collect();
        roots.sort_by_key(|id| depth_of(document, *id));
        let mut covered = HashSet::new();
        let mut changed = false;
        for id in roots {
            if covered.contains(&id) || !document.contains(id) || !self.nodes.contains_key(&id) {
                continue;
            }
            let parent_transform = match document.node(id).parent() {
                Some(parent) => *self
                    .transforms
                    .get(&parent)
                    .expect("the parent transform is computed"),
                None => Transform::IDENTITY,
            };
            changed |= self.refresh_transform_subtree(
                document,
                resolved,
                id,
                parent_transform,
                &mut covered,
            );
            let mut ancestor = document.node(id).parent();
            while let Some(current) = ancestor {
                let bounds = self.compute_subtree_bounds(document, resolved, current);
                if self.subtree_bounds.get(&current) != Some(&bounds) {
                    self.subtree_bounds.insert(current, bounds);
                    changed = true;
                }
                ancestor = document.node(current).parent();
            }
        }
        changed
    }

    fn refresh_transform_subtree(
        &mut self,
        document: &Document,
        resolved: &HashMap<NodeId, ResolvedNode>,
        id: NodeId,
        mut parent_transform: Transform,
        covered: &mut HashSet<NodeId>,
    ) -> bool {
        let rect = *self
            .rects
            .get(&id)
            .unwrap_or_else(|| panic!("node {id:?} has a layout rect"));
        let style = &resolved
            .get(&id)
            .unwrap_or_else(|| panic!("node {id:?} is resolved"))
            .style;
        if style.position == DocumentPosition::Fixed {
            parent_transform = Transform::IDENTITY;
        }
        let spec = StyleTransform::of(style);
        self.transform_specs.insert(id, spec);
        let transform = parent_transform * spec.local(rect);
        let visual = transform.bounds(style.visual_rect(rect));
        let effect = transform.bounds(effect_rect(rect, style));
        let mut changed = false;
        if self.transforms.get(&id) != Some(&transform) {
            self.transforms.insert(id, transform);
            changed = true;
        }
        if self.visual_bounds.get(&id) != Some(&visual) {
            self.visual_bounds.insert(id, visual);
            changed = true;
        }
        if self.effect_bounds.get(&id) != Some(&effect) {
            self.effect_bounds.insert(id, effect);
            changed = true;
        }
        covered.insert(id);
        let mut subtree = effect;
        let children = document.node(id).children().to_vec();
        for child in children {
            if !self.nodes.contains_key(&child) {
                continue;
            }
            changed |=
                self.refresh_transform_subtree(document, resolved, child, transform, covered);
            subtree = subtree.union(
                *self
                    .subtree_bounds
                    .get(&child)
                    .expect("a refreshed child has subtree bounds"),
            );
        }
        subtree = expand_for_blur(subtree, style.blur);
        if self.subtree_bounds.get(&id) != Some(&subtree) {
            self.subtree_bounds.insert(id, subtree);
            changed = true;
        }
        changed
    }

    fn compute_subtree_bounds(
        &self,
        document: &Document,
        resolved: &HashMap<NodeId, ResolvedNode>,
        id: NodeId,
    ) -> Rect {
        let mut bounds = *self.effect_bounds.get(&id).unwrap_or(&Rect::ZERO);
        for child in document.node(id).children() {
            let child_bounds = *self.subtree_bounds.get(child).unwrap_or(&Rect::ZERO);
            bounds = bounds.union(child_bounds);
        }
        let style = &resolved
            .get(&id)
            .unwrap_or_else(|| panic!("node {id:?} is resolved"))
            .style;
        expand_for_blur(bounds, style.blur)
    }

    fn refresh_world_subtree(
        &mut self,
        document: &Document,
        root: NodeId,
        covered: &mut HashSet<NodeId>,
    ) {
        self.transform_dirty.insert(root);
        let (origin, block, scope) = match document.node(root).parent() {
            Some(parent) => {
                let parent_rect = *self
                    .rects
                    .get(&parent)
                    .expect("the parent has a layout rect");
                let offset = self
                    .scroll_offsets
                    .get(&parent)
                    .copied()
                    .unwrap_or(Point::ZERO);
                let origin = Point::new(
                    parent_rect.origin.x - offset.x,
                    parent_rect.origin.y - offset.y,
                );
                let parent_is_scroll = self.scroll_nodes.contains(&parent);
                let parent_meta = self
                    .meta
                    .get(&parent)
                    .expect("the parent carries layout metadata");
                let range = self
                    .scroll_ranges
                    .get(&parent)
                    .copied()
                    .unwrap_or(Size::ZERO);
                let block = child_block(parent_is_scroll, parent_rect, parent_meta, offset, range);
                let scope = if parent_is_scroll {
                    Some(scroll_scope(parent_rect, parent_meta))
                } else {
                    self.ancestor_scope(document, parent)
                };
                (origin, Some(block), scope)
            }
            None => (Point::ZERO, None, None),
        };
        self.refresh_world_node(document, root, origin, block, scope, covered);
    }

    fn ancestor_scope(&self, document: &Document, start: NodeId) -> Option<StickyScope> {
        let mut current = Some(start);
        while let Some(id) = current {
            if self.scroll_nodes.contains(&id) {
                let rect = *self.rects.get(&id)?;
                let meta = self.meta.get(&id)?;
                return Some(scroll_scope(rect, meta));
            }
            current = document.node(id).parent();
        }
        None
    }

    fn refresh_world_node(
        &mut self,
        document: &Document,
        id: NodeId,
        origin: Point,
        parent_block: Option<Rect>,
        scope: Option<StickyScope>,
        covered: &mut HashSet<NodeId>,
    ) {
        let taffy_id = self.nodes[&id];
        let layout = self
            .tree
            .layout(taffy_id)
            .expect("every document node has a taffy layout");
        let local = Rect::new(
            layout.location.x,
            layout.location.y,
            layout.size.width,
            layout.size.height,
        );
        let previous = self.local_rects.insert(id, local);
        if let Some(previous) = previous
            && previous != local
        {
            self.layout_box_changes.insert(id, (previous, local));
        }
        let local = self.local_overrides.get(&id).copied().unwrap_or(local);
        let meta = self
            .meta
            .get(&id)
            .copied()
            .expect("every document node carries layout metadata");
        let mut rect = if meta.position == DocumentPosition::Fixed {
            Rect::new(
                local.origin.x,
                local.origin.y,
                local.size.width,
                local.size.height,
            )
        } else {
            Rect::new(
                origin.x + local.origin.x,
                origin.y + local.origin.y,
                local.size.width,
                local.size.height,
            )
        };
        if meta.position == DocumentPosition::Sticky
            && let (Some(block), Some(scope)) = (parent_block, scope)
        {
            let shift = sticky_shift(&meta, rect, block, &scope);
            rect.origin.x += shift.x;
            rect.origin.y += shift.y;
            self.sticky_states
                .insert(id, sticky_edges(&meta, &scope, shift));
        } else {
            self.sticky_states.remove(&id);
        }
        if self.rects.get(&id) != Some(&rect) {
            self.changed_rects.insert(id);
        }
        self.rects.insert(id, rect);
        covered.insert(id);
        let is_scroll = self.scroll_nodes.contains(&id);
        let offset = self.scroll_offsets.get(&id).copied().unwrap_or(Point::ZERO);
        let range = self.scroll_ranges.get(&id).copied().unwrap_or(Size::ZERO);
        let child_origin = Point::new(rect.origin.x - offset.x, rect.origin.y - offset.y);
        let next_scope = if is_scroll {
            Some(scroll_scope(rect, &meta))
        } else {
            scope
        };
        let next_block = Some(child_block(is_scroll, rect, &meta, offset, range));
        let children = document.node(id).children().to_vec();
        for child in children {
            if !self.nodes.contains_key(&child) {
                continue;
            }
            self.refresh_world_node(
                document,
                child,
                child_origin,
                next_block,
                next_scope,
                covered,
            );
        }
    }

    pub fn refresh_scrolled(&mut self, document: &Document) {
        assert!(
            self.built,
            "the layout tree is built before refreshing scroll rects"
        );
        let mut roots: Vec<NodeId> = self.scroll_dirty.drain().collect();
        roots.sort_by_key(|id| depth_of(document, *id));
        if roots.is_empty() {
            return;
        }
        let mut covered = HashSet::new();
        for id in roots {
            if covered.contains(&id) || !document.contains(id) || !self.nodes.contains_key(&id) {
                continue;
            }
            self.refresh_world_subtree(document, id, &mut covered);
        }
    }

    pub fn set_scroll_offset(&mut self, id: NodeId, offset: Point) -> bool {
        assert!(
            self.nodes.contains_key(&id),
            "only a laid out node carries a scroll offset"
        );
        if self.scroll_offsets.get(&id).copied().unwrap_or(Point::ZERO) == offset {
            return false;
        }
        if offset == Point::ZERO {
            self.scroll_offsets.remove(&id);
        } else {
            self.scroll_offsets.insert(id, offset);
        }
        self.scroll_dirty.insert(id);
        true
    }

    pub fn scroll_offset(&self, id: NodeId) -> Point {
        self.scroll_offsets.get(&id).copied().unwrap_or(Point::ZERO)
    }

    pub fn scroll_range(&self, id: NodeId) -> Size {
        self.scroll_ranges.get(&id).copied().unwrap_or(Size::ZERO)
    }

    pub fn layout_box(&self, id: NodeId) -> Option<Rect> {
        self.local_rects.get(&id).copied()
    }

    pub fn take_layout_box_changes(&mut self) -> Vec<(NodeId, Rect, Rect)> {
        let mut changes: Vec<(NodeId, Rect, Rect)> = std::mem::take(&mut self.layout_box_changes)
            .into_iter()
            .map(|(id, (old, new))| (id, old, new))
            .collect();
        changes.sort_by_key(|(id, _, _)| id.as_u64());
        changes
    }

    pub fn set_local_override(&mut self, id: NodeId, rect: Rect) -> bool {
        if self.local_overrides.get(&id) == Some(&rect) {
            return false;
        }
        self.local_overrides.insert(id, rect);
        self.display_dirty.insert(id);
        true
    }

    pub fn clear_local_override(&mut self, id: NodeId) -> bool {
        if self.local_overrides.remove(&id).is_none() {
            return false;
        }
        self.display_dirty.insert(id);
        true
    }

    pub fn refresh_animated(&mut self, document: &Document) -> bool {
        if self.display_dirty.is_empty() {
            return false;
        }
        let mut roots: Vec<NodeId> = self.display_dirty.drain().collect();
        roots.sort_by_key(|id| depth_of(document, *id));
        let mut covered = HashSet::new();
        let mut changed = false;
        for id in roots {
            if covered.contains(&id) || !document.contains(id) || !self.nodes.contains_key(&id) {
                continue;
            }
            self.refresh_world_subtree(document, id, &mut covered);
            changed = true;
        }
        changed
    }

    pub fn rects(&self) -> &HashMap<NodeId, Rect> {
        &self.rects
    }

    pub fn rect(&self, id: NodeId) -> Option<&Rect> {
        self.rects.get(&id)
    }

    pub fn stuck_state(&self, id: NodeId) -> StuckState {
        self.sticky_states.get(&id).copied().unwrap_or_default()
    }

    pub fn transform(&self, id: NodeId) -> Transform {
        *self.transforms.get(&id).unwrap_or(&Transform::IDENTITY)
    }

    pub fn visual_bounds(&self, id: NodeId) -> Option<&Rect> {
        self.visual_bounds.get(&id)
    }

    pub fn subtree_bounds(&self, id: NodeId) -> Option<&Rect> {
        self.subtree_bounds.get(&id)
    }

    pub fn node_dirty(&self, id: NodeId) -> bool {
        let taffy_id = self.nodes.get(&id).expect("the node is laid out");
        self.tree
            .dirty(*taffy_id)
            .expect("taffy reports dirtiness for a known node")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AnchorProperty {
    Top,
    Right,
    Bottom,
    Left,
    MarginTop,
    MarginRight,
    MarginBottom,
    MarginLeft,
}

impl AnchorProperty {
    fn horizontal(self) -> bool {
        matches!(
            self,
            Self::Left | Self::Right | Self::MarginLeft | Self::MarginRight
        )
    }

    fn inset_from_end(self) -> bool {
        matches!(self, Self::Right | Self::Bottom)
    }
}

struct AnchorRectWalk<'a> {
    document: &'a Document,
    resolved: &'a HashMap<NodeId, ResolvedNode>,
    tree: &'a TaffyTree<NodeId>,
    nodes: &'a HashMap<NodeId, taffy::NodeId>,
    scroll_offsets: &'a HashMap<NodeId, Point>,
    scroll_nodes: &'a HashSet<NodeId>,
    rects: HashMap<NodeId, Rect>,
}

impl AnchorRectWalk<'_> {
    fn walk(&mut self, id: NodeId, origin: Point) {
        let layout = self
            .tree
            .layout(self.nodes[&id])
            .expect("every document node has a taffy layout");
        let local = Rect::new(
            layout.location.x,
            layout.location.y,
            layout.size.width,
            layout.size.height,
        );
        let fixed = self
            .resolved
            .get(&id)
            .is_some_and(|node| node.style.position == DocumentPosition::Fixed);
        let rect = if fixed {
            local
        } else {
            Rect::new(
                origin.x + local.origin.x,
                origin.y + local.origin.y,
                local.size.width,
                local.size.height,
            )
        };
        self.rects.insert(id, rect);
        let offset = self.scroll_offsets.get(&id).copied().unwrap_or(Point::ZERO);
        let child_origin = if self.scroll_nodes.contains(&id) {
            Point::new(rect.origin.x - offset.x, rect.origin.y - offset.y)
        } else {
            rect.origin
        };
        for child in self.document.node(id).children() {
            if self.nodes.contains_key(child) {
                self.walk(*child, child_origin);
            }
        }
    }
}

fn anchor_world_rects(
    document: &Document,
    resolved: &HashMap<NodeId, ResolvedNode>,
    tree: &TaffyTree<NodeId>,
    nodes: &HashMap<NodeId, taffy::NodeId>,
    scroll_offsets: &HashMap<NodeId, Point>,
    scroll_nodes: &HashSet<NodeId>,
) -> HashMap<NodeId, Rect> {
    let mut walk = AnchorRectWalk {
        document,
        resolved,
        tree,
        nodes,
        scroll_offsets,
        scroll_nodes,
        rects: HashMap::new(),
    };
    walk.walk(document.root(), Point::ZERO);
    walk.rects
}

fn anchor_fallback(fallback: Option<CssLength>, extent: f32, message: &str) -> f32 {
    fallback
        .unwrap_or_else(|| panic!("{message}"))
        .resolve(extent)
}

struct AnchorContext<'a> {
    document: &'a Document,
    resolved: &'a HashMap<NodeId, ResolvedNode>,
    world: &'a HashMap<NodeId, Rect>,
}

impl AnchorContext<'_> {
    fn target(&self, explicit: Option<&str>, style: &Style, requester: NodeId) -> Option<NodeId> {
        let name = explicit
            .map(str::to_string)
            .or_else(|| style.position_anchor.clone())?;
        let mut found = None;
        for id in self.document.preorder() {
            if !self.world.contains_key(&id) {
                continue;
            }
            let Some(node) = self.resolved.get(&id) else {
                continue;
            };
            if !node.style.anchor_names.contains(&name) {
                continue;
            }
            if !self.in_scope(id, requester, &name) {
                continue;
            }
            found = Some(id);
        }
        found
    }

    fn in_scope(&self, anchor: NodeId, requester: NodeId, name: &str) -> bool {
        let mut current = Some(anchor);
        while let Some(id) = current {
            if let Some(node) = self.resolved.get(&id)
                && !node.style.anchor_scope.is_none()
                && node.style.anchor_scope.matches(name)
                && !self.is_descendant(requester, id)
            {
                return false;
            }
            current = self.document.node(id).parent();
        }
        true
    }

    fn is_descendant(&self, node: NodeId, ancestor: NodeId) -> bool {
        let mut current = Some(node);
        while let Some(id) = current {
            if id == ancestor {
                return true;
            }
            current = self.document.node(id).parent();
        }
        false
    }

    fn resolve_function(
        &self,
        function: &AnchorFunction,
        style: &Style,
        requester: NodeId,
        property: AnchorProperty,
        containing_block: Rect,
    ) -> f32 {
        let horizontal = property.horizontal();
        let extent = if horizontal {
            containing_block.size.width
        } else {
            containing_block.size.height
        };
        let fallback = || {
            anchor_fallback(
                function.fallback,
                extent,
                "an anchor() function resolves its anchor or declares a fallback",
            )
        };
        let Some(target) = self.target(function.anchor.as_deref(), style, requester) else {
            return fallback();
        };
        let compatible = match function.side {
            AnchorSide::Percent(_) | AnchorSide::Center | AnchorSide::Start | AnchorSide::End => {
                true
            }
            AnchorSide::Left | AnchorSide::Right => horizontal,
            AnchorSide::Top | AnchorSide::Bottom => !horizontal,
        };
        if !compatible {
            return fallback();
        }
        let anchor_rect = *self
            .world
            .get(&target)
            .expect("an anchor target has a layout rect");
        let (origin, anchor_origin, anchor_size) = if horizontal {
            (
                containing_block.origin.x,
                anchor_rect.origin.x,
                anchor_rect.size.width,
            )
        } else {
            (
                containing_block.origin.y,
                anchor_rect.origin.y,
                anchor_rect.size.height,
            )
        };
        let start = anchor_origin - origin;
        let point = match function.side {
            AnchorSide::Top | AnchorSide::Left | AnchorSide::Start => start,
            AnchorSide::Bottom | AnchorSide::Right | AnchorSide::End => start + anchor_size,
            AnchorSide::Center => start + anchor_size * 0.5,
            AnchorSide::Percent(percent) => start + anchor_size * percent / 100.0,
        };
        if property.inset_from_end() {
            extent - point
        } else {
            point
        }
    }

    fn resolve_size_function(
        &self,
        function: &AnchorSizeFunction,
        style: &Style,
        requester: NodeId,
        horizontal: bool,
        containing_block: Size,
    ) -> f32 {
        let extent = if horizontal {
            containing_block.width
        } else {
            containing_block.height
        };
        let Some(target) = self.target(function.anchor.as_deref(), style, requester) else {
            return anchor_fallback(
                function.fallback,
                extent,
                "an anchor-size() function resolves its anchor or declares a fallback",
            );
        };
        let anchor_rect = *self
            .world
            .get(&target)
            .expect("an anchor target has a layout rect");
        let size = function.size.unwrap_or(if horizontal {
            AnchorSize::Width
        } else {
            AnchorSize::Height
        });
        if size.horizontal() {
            anchor_rect.size.width
        } else {
            anchor_rect.size.height
        }
    }

    fn resolve_length(
        &self,
        anchor: &AnchorLength,
        style: &Style,
        requester: NodeId,
        property: AnchorProperty,
        containing_block: Rect,
    ) -> f32 {
        match anchor {
            AnchorLength::Anchor(function) => {
                self.resolve_function(function, style, requester, property, containing_block)
            }
            AnchorLength::Size(function) => self.resolve_size_function(
                function,
                style,
                requester,
                property.horizontal(),
                containing_block.size,
            ),
        }
    }
}

#[derive(Clone)]
struct AreaCandidate {
    area: PositionArea,
    tactic: PositionTryTactic,
}

#[derive(Clone, Copy)]
enum AreaAlignment {
    Start,
    Center,
    End,
    AnchorCenter,
    Stretch,
}

fn default_area_alignment(axis: PositionAreaAxis) -> AreaAlignment {
    if axis.center() || axis.span_all() {
        AreaAlignment::AnchorCenter
    } else if axis.start == 0 {
        AreaAlignment::End
    } else {
        AreaAlignment::Start
    }
}

fn resolve_area_alignment(
    explicit: Option<DocumentAlignSelf>,
    default: AreaAlignment,
) -> AreaAlignment {
    match explicit {
        None | Some(DocumentAlignSelf::Auto) => default,
        Some(DocumentAlignSelf::Start | DocumentAlignSelf::Baseline) => AreaAlignment::Start,
        Some(DocumentAlignSelf::Center) => AreaAlignment::Center,
        Some(DocumentAlignSelf::End) => AreaAlignment::End,
        Some(DocumentAlignSelf::Stretch) => AreaAlignment::Stretch,
    }
}

fn position_area_rect(area: PositionArea, containing_block: Rect, anchor: Rect) -> Rect {
    let xs = [
        containing_block.origin.x.min(anchor.origin.x),
        anchor.origin.x,
        anchor.right(),
        containing_block.right().max(anchor.right()),
    ];
    let ys = [
        containing_block.origin.y.min(anchor.origin.y),
        anchor.origin.y,
        anchor.bottom(),
        containing_block.bottom().max(anchor.bottom()),
    ];
    let x0 = xs[area.columns.start as usize];
    let x1 = xs[area.columns.end as usize];
    let y0 = ys[area.rows.start as usize];
    let y1 = ys[area.rows.end as usize];
    Rect::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
}

fn tactic_margins(mut margins: Edges, tactic: &PositionTryTactic) -> Edges {
    for operation in &tactic.operations {
        match operation {
            TryTactic::FlipStart => {
                std::mem::swap(&mut margins.top, &mut margins.left);
                std::mem::swap(&mut margins.bottom, &mut margins.right);
            }
            TryTactic::FlipBlock | TryTactic::FlipY => {
                std::mem::swap(&mut margins.top, &mut margins.bottom);
            }
            TryTactic::FlipInline | TryTactic::FlipX => {
                std::mem::swap(&mut margins.left, &mut margins.right);
            }
        }
    }
    margins
}

fn place_area_axis(
    area: (f32, f32),
    anchor_center: f32,
    size: f32,
    margins: (f32, f32),
    alignment: AreaAlignment,
    auto_size: bool,
) -> (f32, Option<f32>) {
    let (area_start, area_end) = area;
    let (margin_start, margin_end) = margins;
    let available = (area_end - area_start).max(0.0);
    match alignment {
        AreaAlignment::Stretch if auto_size => {
            let stretched = (available - margin_start - margin_end).max(0.0);
            (area_start + margin_start, Some(stretched))
        }
        AreaAlignment::Stretch | AreaAlignment::Start => (area_start + margin_start, None),
        AreaAlignment::End => (area_end - margin_end - size, None),
        AreaAlignment::Center => {
            let free = available - margin_start - margin_end - size;
            (area_start + margin_start + free * 0.5, None)
        }
        AreaAlignment::AnchorCenter => (
            anchor_center - (margin_start + size + margin_end) * 0.5 + margin_start,
            None,
        ),
    }
}

fn compute_area_placement(
    style: &Style,
    base_margins: Edges,
    candidate: &AreaCandidate,
    containing_block: Rect,
    anchor_rect: Rect,
    measured: Size,
) -> (Rect, Edges, Option<f32>, Option<f32>) {
    let area = position_area_rect(candidate.area, containing_block, anchor_rect);
    let margins = tactic_margins(base_margins, &candidate.tactic);
    let width = match style.width {
        DocumentDimension::Percent(percent) => area.size.width * percent / 100.0,
        _ => measured.width,
    };
    let height = match style.height {
        DocumentDimension::Percent(percent) => area.size.height * percent / 100.0,
        _ => measured.height,
    };
    let auto_width = matches!(style.width, DocumentDimension::Auto);
    let auto_height = matches!(style.height, DocumentDimension::Auto);
    let horizontal = resolve_area_alignment(
        style.justify_self,
        default_area_alignment(candidate.area.columns),
    );
    let vertical = resolve_area_alignment(
        style.align_self,
        default_area_alignment(candidate.area.rows),
    );
    let anchor_center_x = anchor_rect.origin.x + anchor_rect.size.width * 0.5;
    let anchor_center_y = anchor_rect.origin.y + anchor_rect.size.height * 0.5;
    let (x, stretched_width) = place_area_axis(
        (area.origin.x, area.right()),
        anchor_center_x,
        width,
        (margins.left, margins.right),
        horizontal,
        auto_width,
    );
    let (y, stretched_height) = place_area_axis(
        (area.origin.y, area.bottom()),
        anchor_center_y,
        height,
        (margins.top, margins.bottom),
        vertical,
        auto_height,
    );
    let final_width = stretched_width.unwrap_or(width);
    let final_height = stretched_height.unwrap_or(height);
    (
        Rect::new(x, y, final_width, final_height),
        margins,
        stretched_width,
        stretched_height,
    )
}

fn area_placement_fits(rect: Rect, margins: Edges, containing_block: Rect) -> bool {
    let epsilon = 0.01;
    let left = rect.origin.x - margins.left;
    let top = rect.origin.y - margins.top;
    let right = rect.right() + margins.right;
    let bottom = rect.bottom() + margins.bottom;
    left >= containing_block.origin.x - epsilon
        && top >= containing_block.origin.y - epsilon
        && right <= containing_block.right() + epsilon
        && bottom <= containing_block.bottom() + epsilon
}

fn apply_area_placement(
    resolved_style: &mut TaffyStyle,
    style: &Style,
    containing_block: Rect,
    placement: Rect,
    stretched_width: Option<f32>,
    stretched_height: Option<f32>,
) {
    resolved_style.inset.left =
        LengthPercentageAuto::length(placement.origin.x - containing_block.origin.x);
    resolved_style.inset.top =
        LengthPercentageAuto::length(placement.origin.y - containing_block.origin.y);
    resolved_style.inset.right = LengthPercentageAuto::auto();
    resolved_style.inset.bottom = LengthPercentageAuto::auto();
    resolved_style.margin = TaffyRect {
        left: LengthPercentageAuto::length(0.0),
        right: LengthPercentageAuto::length(0.0),
        top: LengthPercentageAuto::length(0.0),
        bottom: LengthPercentageAuto::length(0.0),
    };
    if let Some(width) = stretched_width {
        resolved_style.size.width = Dimension::length(width);
    } else if matches!(style.width, DocumentDimension::Percent(_)) {
        resolved_style.size.width = Dimension::length(placement.size.width);
    }
    if let Some(height) = stretched_height {
        resolved_style.size.height = Dimension::length(height);
    } else if matches!(style.height, DocumentDimension::Percent(_)) {
        resolved_style.size.height = Dimension::length(placement.size.height);
    }
}

fn resolve_anchor_style(
    document: &Document,
    resolved: &HashMap<NodeId, ResolvedNode>,
    id: NodeId,
    base: &TaffyStyle,
    world: &HashMap<NodeId, Rect>,
    viewport: Rect,
) -> TaffyStyle {
    let node = resolved.get(&id).expect("an anchored node is resolved");
    let style = &node.style;
    assert!(
        matches!(
            style.position,
            DocumentPosition::Absolute | DocumentPosition::Fixed
        ),
        "anchor positioning applies to absolutely or fixed positioned nodes"
    );
    let parent = document
        .node(id)
        .parent()
        .expect("an anchored node has a parent");
    let parent_rect = *world
        .get(&parent)
        .expect("the anchored node parent has a layout rect");
    let parent_border = resolved
        .get(&parent)
        .expect("the parent is resolved")
        .style
        .border_width;
    let containing_block = if style.position == DocumentPosition::Fixed {
        viewport
    } else {
        parent_rect.inset(parent_border)
    };
    let anchors_ctx = AnchorContext {
        document,
        resolved,
        world,
    };
    let mut resolved_style = base.clone();
    let mut resolved_margins = style.margin;
    for (anchor, property) in [
        (style.anchors.top.as_ref(), AnchorProperty::Top),
        (style.anchors.right.as_ref(), AnchorProperty::Right),
        (style.anchors.bottom.as_ref(), AnchorProperty::Bottom),
        (style.anchors.left.as_ref(), AnchorProperty::Left),
    ] {
        if let Some(anchor) = anchor {
            let value = anchors_ctx.resolve_length(anchor, style, id, property, containing_block);
            let inset = LengthPercentageAuto::length(value);
            match property {
                AnchorProperty::Top => resolved_style.inset.top = inset,
                AnchorProperty::Right => resolved_style.inset.right = inset,
                AnchorProperty::Bottom => resolved_style.inset.bottom = inset,
                AnchorProperty::Left => resolved_style.inset.left = inset,
                AnchorProperty::MarginTop
                | AnchorProperty::MarginRight
                | AnchorProperty::MarginBottom
                | AnchorProperty::MarginLeft => unreachable!("insets resolve inset properties"),
            }
        }
    }
    for (anchor, property) in [
        (style.anchors.margin_top.as_ref(), AnchorProperty::MarginTop),
        (
            style.anchors.margin_right.as_ref(),
            AnchorProperty::MarginRight,
        ),
        (
            style.anchors.margin_bottom.as_ref(),
            AnchorProperty::MarginBottom,
        ),
        (
            style.anchors.margin_left.as_ref(),
            AnchorProperty::MarginLeft,
        ),
    ] {
        if let Some(anchor) = anchor {
            let value = anchors_ctx.resolve_length(anchor, style, id, property, containing_block);
            let margin = LengthPercentageAuto::length(value);
            match property {
                AnchorProperty::MarginTop => {
                    resolved_style.margin.top = margin;
                    resolved_margins.top = value;
                }
                AnchorProperty::MarginRight => {
                    resolved_style.margin.right = margin;
                    resolved_margins.right = value;
                }
                AnchorProperty::MarginBottom => {
                    resolved_style.margin.bottom = margin;
                    resolved_margins.bottom = value;
                }
                AnchorProperty::MarginLeft => {
                    resolved_style.margin.left = margin;
                    resolved_margins.left = value;
                }
                AnchorProperty::Top
                | AnchorProperty::Right
                | AnchorProperty::Bottom
                | AnchorProperty::Left => unreachable!("margins resolve margin properties"),
            }
        }
    }
    let size_extent = containing_block.size;
    let resolve_size = |function: &AnchorSizeFunction, horizontal: bool| {
        anchors_ctx.resolve_size_function(function, style, id, horizontal, size_extent)
    };
    if let Some(function) = &style.anchors.width {
        resolved_style.size.width = Dimension::length(resolve_size(function, true));
    }
    if let Some(function) = &style.anchors.height {
        resolved_style.size.height = Dimension::length(resolve_size(function, false));
    }
    if let Some(function) = &style.anchors.min_width {
        resolved_style.min_size.width = LengthPercentageAuto::length(resolve_size(function, true));
    }
    if let Some(function) = &style.anchors.max_width {
        resolved_style.max_size.width = LengthPercentageAuto::length(resolve_size(function, true));
    }
    if let Some(function) = &style.anchors.min_height {
        resolved_style.min_size.height =
            LengthPercentageAuto::length(resolve_size(function, false));
    }
    if let Some(function) = &style.anchors.max_height {
        resolved_style.max_size.height =
            LengthPercentageAuto::length(resolve_size(function, false));
    }
    if let Some(primary) = style.position_area
        && let Some(anchor_id) = anchors_ctx.target(None, style, id)
        && let Some(anchor_rect) = world.get(&anchor_id).copied()
    {
        let mut candidates = vec![AreaCandidate {
            area: primary,
            tactic: PositionTryTactic::default(),
        }];
        for fallback in &style.position_try_fallbacks {
            match fallback {
                PositionTryFallback::Area(area) => candidates.push(AreaCandidate {
                    area: *area,
                    tactic: PositionTryTactic::default(),
                }),
                PositionTryFallback::Tactic(tactic) => candidates.push(AreaCandidate {
                    area: tactic.apply(primary),
                    tactic: tactic.clone(),
                }),
            }
        }
        if style.position_try_order.active() {
            let horizontal = style.position_try_order.horizontal();
            candidates.sort_by(|left, right| {
                let left_rect = position_area_rect(left.area, containing_block, anchor_rect);
                let right_rect = position_area_rect(right.area, containing_block, anchor_rect);
                let left_metric = if horizontal {
                    left_rect.size.width
                } else {
                    left_rect.size.height
                };
                let right_metric = if horizontal {
                    right_rect.size.width
                } else {
                    right_rect.size.height
                };
                right_metric.total_cmp(&left_metric)
            });
        }
        let measured = world.get(&id).map_or(Size::ZERO, |rect| rect.size);
        let placements: Vec<_> = candidates
            .iter()
            .map(|candidate| {
                compute_area_placement(
                    style,
                    resolved_margins,
                    candidate,
                    containing_block,
                    anchor_rect,
                    measured,
                )
            })
            .collect();
        let chosen = placements
            .iter()
            .position(|(rect, margins, _, _)| {
                area_placement_fits(*rect, *margins, containing_block)
            })
            .unwrap_or(0);
        let (placement, _, stretched_width, stretched_height) = placements[chosen];
        apply_area_placement(
            &mut resolved_style,
            style,
            containing_block,
            placement,
            stretched_width,
            stretched_height,
        );
    }
    resolved_style
}

struct LayoutPass<'a> {
    document: &'a Document,
    resolved: &'a HashMap<NodeId, ResolvedNode>,
    text: &'a mut TextEngine,
    viewport: Size,
    color_scheme: ColorScheme,
    measured_widths: &'a mut HashMap<NodeId, Option<f32>>,
}

impl LayoutPass<'_> {
    fn run(
        &mut self,
        tree: &mut TaffyTree<NodeId>,
        root_taffy: taffy::NodeId,
        available: TaffySize<AvailableSpace>,
    ) {
        let document = self.document;
        let resolved = self.resolved;
        let text = &mut *self.text;
        let viewport = self.viewport;
        let color_scheme = self.color_scheme;
        let measured_widths = &mut *self.measured_widths;
        tree.compute_layout_with_measure(
            root_taffy,
            available,
            |inputs, _node_id, context, style| {
                let document_id = *context.expect("a measured leaf carries its document node id");
                if document.node(document_id).kind() != NodeKind::Text {
                    return taffy::compute_leaf_layout(
                        inputs,
                        style,
                        |_, _| 0.0,
                        |_, _| TaffySize::ZERO,
                    );
                }
                let resolved_node = resolved
                    .get(&document_id)
                    .expect("every measured node is resolved");
                let role = document.node(document_id).role();
                let content_sized = resolved_node.style.field_sizing
                    == DocumentFieldSizing::Content
                    && role.is_field_control();
                taffy::compute_leaf_layout(
                    inputs,
                    style,
                    |_, _| 0.0,
                    |known, space| {
                        if let (Some(width), Some(height)) = (known.width, known.height) {
                            return TaffySize { width, height };
                        }
                        let max_width = if content_sized {
                            None
                        } else {
                            match space.width {
                                AvailableSpace::Definite(width) => Some(width.max(0.0)),
                                AvailableSpace::MinContent => Some(0.0),
                                AvailableSpace::MaxContent => None,
                            }
                        };
                        measured_widths.insert(document_id, max_width);
                        if let Some(document) = &resolved_node.document {
                            let format = text_format(&resolved_node.style.text);
                            let layout = spes_text::layout_rich_document_with_scheme(
                                text,
                                document,
                                &format,
                                max_width.unwrap_or(viewport.width.max(1.0)),
                                color_scheme,
                            );
                            return TaffySize {
                                width: max_width.unwrap_or(layout.size.width),
                                height: layout.size.height,
                            };
                        }
                        let placeholder = if content_sized
                            && resolved_node.text.as_deref().unwrap_or("").is_empty()
                        {
                            resolved_node.placeholder.as_deref().unwrap_or("")
                        } else {
                            ""
                        };
                        let fixed_default = resolved_node.style.field_sizing
                            == DocumentFieldSizing::Fixed
                            && role.is_field_control();
                        let fixed_text = if fixed_default && resolved_node.document.is_none() {
                            if role == spes_document::Role::Select {
                                resolved_node
                                    .select
                                    .as_ref()
                                    .and_then(|select| {
                                        select
                                            .options()
                                            .iter()
                                            .map(|option| option.label())
                                            .chain(resolved_node.placeholder.as_deref())
                                            .max_by_key(|label| label.len())
                                    })
                                    .unwrap_or("")
                                    .to_string()
                            } else {
                                "0".repeat(20)
                            }
                        } else {
                            String::new()
                        };
                        let fixed_multiline =
                            fixed_default && role == spes_document::Role::MultilineTextInput;
                        if fixed_default {
                            let format = text_format(&resolved_node.style.text);
                            let text_style = &resolved_node.style.text;
                            let shaped = text.shape_limited(
                                &fixed_text,
                                &format,
                                max_width,
                                text_style.max_lines,
                                text_overflow(text_style.overflow),
                            );
                            let height = if fixed_multiline {
                                shaped.size.height * 2.0
                            } else {
                                shaped.size.height
                            };
                            TaffySize {
                                width: shaped.size.width,
                                height,
                            }
                        } else {
                            let shaped = if !placeholder.is_empty() {
                                let format = text_format(&resolved_node.style.text);
                                let text_style = &resolved_node.style.text;
                                text.shape_limited(
                                    placeholder,
                                    &format,
                                    max_width,
                                    text_style.max_lines,
                                    text_overflow(text_style.overflow),
                                )
                            } else if resolved_node.spans.is_empty() {
                                let format = text_format(&resolved_node.style.text);
                                let content = resolved_node.text.as_deref().unwrap_or("");
                                let text_style = &resolved_node.style.text;
                                text.shape_limited(
                                    content,
                                    &format,
                                    max_width,
                                    text_style.max_lines,
                                    text_overflow(text_style.overflow),
                                )
                            } else {
                                let formats: Vec<TextFormat> = resolved_node
                                    .spans
                                    .iter()
                                    .map(|span| {
                                        text_format_with_patch(
                                            &resolved_node.style.text,
                                            &span.style,
                                        )
                                    })
                                    .collect();
                                let runs: Vec<(&str, &TextFormat)> = resolved_node
                                    .spans
                                    .iter()
                                    .zip(formats.iter())
                                    .map(|(span, format)| (span.text.as_str(), format))
                                    .collect();
                                let text_style = &resolved_node.style.text;
                                text.shape_spans_limited(
                                    &runs,
                                    max_width,
                                    text_style.max_lines,
                                    text_overflow(text_style.overflow),
                                )
                            };
                            TaffySize {
                                width: shaped.size.width,
                                height: shaped.size.height,
                            }
                        }
                    },
                )
            },
        )
        .expect("the document tree is valid for taffy");
    }
}

fn subgrid_style(
    document: &Document,
    resolved: &HashMap<NodeId, ResolvedNode>,
    tree: &TaffyTree<NodeId>,
    nodes: &HashMap<NodeId, taffy::NodeId>,
    styles: &HashMap<NodeId, TaffyStyle>,
    id: NodeId,
) -> Option<TaffyStyle> {
    let parent_id = document.node(id).parent()?;
    let parent_style = &resolved.get(&parent_id)?.style;
    assert!(
        parent_style.display == DocumentDisplay::Grid,
        "a subgrid node is a grid item of a grid container"
    );
    let parent_taffy = *nodes.get(&parent_id)?;
    let DetailedLayoutInfo::Grid(info) = tree.detailed_layout_info(parent_taffy) else {
        panic!("the parent grid reports detailed layout information");
    };
    let mut item_index = 0usize;
    let mut found = None;
    let mut children: Vec<NodeId> = document.node(parent_id).children().to_vec();
    children.sort_by_key(|child| {
        resolved
            .get(child)
            .map_or(0, |resolved| resolved.style.order)
    });
    for child in &children {
        let child_resolved = resolved.get(child)?;
        if !child_resolved.visible
            || child_resolved.style.display == DocumentDisplay::None
            || matches!(
                child_resolved.style.position,
                DocumentPosition::Absolute | DocumentPosition::Fixed
            )
        {
            continue;
        }
        if *child == id {
            found = Some(item_index);
            break;
        }
        item_index += 1;
    }
    let item_index = found?;
    let item = info.items.get(item_index)?;
    let base = styles.get(&id)?.clone();
    let mut applied = base;
    let style = &resolved.get(&id)?.style;
    if style.grid_subgrid_columns {
        let start = item.column_start as usize;
        let end = item.column_end as usize;
        assert!(
            start >= 1 && end > start && end - 1 <= info.columns.positions.len(),
            "the subgrid column span lies within the parent grid tracks"
        );
        applied.grid_template_columns = info.columns.positions[start - 1..end - 1]
            .iter()
            .map(|track| {
                let length = (track.end - track.start).max(0.0);
                GridTemplateComponent::Single(TrackSizingFunction {
                    min: MinTrackSizingFunction::length(length),
                    max: MaxTrackSizingFunction::length(length),
                })
            })
            .collect();
        applied.gap.width =
            TaffyLengthPercentage::length(parent_style.column_gap.unwrap_or(parent_style.gap));
    }
    if style.grid_subgrid_rows {
        let start = item.row_start as usize;
        let end = item.row_end as usize;
        assert!(
            start >= 1 && end > start && end - 1 <= info.rows.positions.len(),
            "the subgrid row span lies within the parent grid tracks"
        );
        applied.grid_template_rows = info.rows.positions[start - 1..end - 1]
            .iter()
            .map(|track| {
                let length = (track.end - track.start).max(0.0);
                GridTemplateComponent::Single(TrackSizingFunction {
                    min: MinTrackSizingFunction::length(length),
                    max: MaxTrackSizingFunction::length(length),
                })
            })
            .collect();
        applied.gap.height =
            TaffyLengthPercentage::length(parent_style.row_gap.unwrap_or(parent_style.gap));
    }
    Some(applied)
}

fn placement_span(start: DocumentGridPlacement, end: DocumentGridPlacement) -> usize {
    let span = match (start, end) {
        (DocumentGridPlacement::Line(start), DocumentGridPlacement::Line(end)) if start != end => {
            (i32::from(end) - i32::from(start)).unsigned_abs() as usize
        }
        (DocumentGridPlacement::Span(count), _) | (_, DocumentGridPlacement::Span(count)) => {
            usize::from(count)
        }
        _ => 1,
    };
    span.max(1)
}

fn build_tree(
    tree: &mut TaffyTree<NodeId>,
    document: &Document,
    resolved: &HashMap<NodeId, ResolvedNode>,
    id: NodeId,
    mapping: &mut HashMap<NodeId, taffy::NodeId>,
    styles: &mut HashMap<NodeId, TaffyStyle>,
    scroll_nodes: &mut HashSet<NodeId>,
) -> taffy::NodeId {
    let node = document.node(id);
    let resolved_node = resolved.get(&id).expect("every document node is resolved");
    let style = taffy_style(&resolved_node.style, resolved_node.visible);
    styles.insert(id, style.clone());
    if resolved_node.style.overflow == DocumentOverflow::Scroll {
        scroll_nodes.insert(id);
    }
    let mut ordered: Vec<NodeId> = node.children().to_vec();
    if matches!(
        style.display,
        taffy::style::Display::Flex | taffy::style::Display::Grid
    ) {
        ordered.sort_by_key(|child| {
            resolved
                .get(child)
                .map_or(0, |resolved| resolved.style.order)
        });
    }
    let children: Vec<taffy::NodeId> = ordered
        .iter()
        .map(|child| {
            build_tree(
                tree,
                document,
                resolved,
                *child,
                mapping,
                styles,
                scroll_nodes,
            )
        })
        .collect();
    let taffy_id = if children.is_empty() {
        tree.new_leaf_with_context(style, id)
            .expect("taffy accepts a leaf node")
    } else {
        tree.new_with_children(style, &children)
            .expect("taffy accepts a parent node")
    };
    mapping.insert(id, taffy_id);
    taffy_id
}

struct RectWalk<'a> {
    tree: &'a TaffyTree<NodeId>,
    mapping: &'a HashMap<NodeId, taffy::NodeId>,
    document: &'a Document,
    local: &'a mut HashMap<NodeId, Rect>,
    overrides: &'a HashMap<NodeId, Rect>,
    world: &'a mut HashMap<NodeId, Rect>,
    sticky: &'a mut HashMap<NodeId, StuckState>,
    scroll_offsets: &'a HashMap<NodeId, Point>,
    scroll_ranges: &'a HashMap<NodeId, Size>,
    scroll_nodes: &'a HashSet<NodeId>,
    meta: &'a HashMap<NodeId, LayoutMeta>,
}

impl RectWalk<'_> {
    fn collect(
        &mut self,
        id: NodeId,
        origin: Point,
        parent_block: Option<Rect>,
        scope: Option<StickyScope>,
    ) {
        let layout = self
            .tree
            .layout(self.mapping[&id])
            .expect("every document node has a taffy layout");
        let local = Rect::new(
            layout.location.x,
            layout.location.y,
            layout.size.width,
            layout.size.height,
        );
        self.local.insert(id, local);
        let local = self.overrides.get(&id).copied().unwrap_or(local);
        let meta = *self
            .meta
            .get(&id)
            .expect("every document node carries layout metadata");
        let mut rect = if meta.position == DocumentPosition::Fixed {
            Rect::new(
                local.origin.x,
                local.origin.y,
                local.size.width,
                local.size.height,
            )
        } else {
            Rect::new(
                origin.x + local.origin.x,
                origin.y + local.origin.y,
                local.size.width,
                local.size.height,
            )
        };
        if meta.position == DocumentPosition::Sticky
            && let (Some(block), Some(scope)) = (parent_block, scope)
        {
            let shift = sticky_shift(&meta, rect, block, &scope);
            rect.origin.x += shift.x;
            rect.origin.y += shift.y;
            self.sticky.insert(id, sticky_edges(&meta, &scope, shift));
        } else {
            self.sticky.remove(&id);
        }
        self.world.insert(id, rect);
        let is_scroll = self.scroll_nodes.contains(&id);
        let offset = self.scroll_offsets.get(&id).copied().unwrap_or(Point::ZERO);
        let range = self.scroll_ranges.get(&id).copied().unwrap_or(Size::ZERO);
        let child_origin = Point::new(rect.origin.x - offset.x, rect.origin.y - offset.y);
        let next_scope = if is_scroll {
            Some(scroll_scope(rect, &meta))
        } else {
            scope
        };
        let next_block = Some(child_block(is_scroll, rect, &meta, offset, range));
        for child in self.document.node(id).children() {
            self.collect(*child, child_origin, next_block, next_scope);
        }
    }
}

fn depth_of(document: &Document, id: NodeId) -> usize {
    let mut depth = 0;
    let mut current = document.node(id).parent();
    while let Some(parent) = current {
        depth += 1;
        current = document.node(parent).parent();
    }
    depth
}

fn taffy_style(style: &Style, visible: bool) -> TaffyStyle {
    let (grid_column, grid_row) = match &style.grid_area {
        Some(name) => {
            let placement = TaffyGridPlacement::NamedLine(name.clone(), 0);
            let line = TaffyLine {
                start: placement.clone(),
                end: placement,
            };
            (line.clone(), line)
        }
        None => (grid_axis(style.grid_column), grid_axis(style.grid_row)),
    };
    TaffyStyle {
        display: if !visible {
            Display::None
        } else {
            match style.display {
                DocumentDisplay::Flex => Display::Flex,
                DocumentDisplay::Grid => Display::Grid,
                DocumentDisplay::Block => Display::Block,
                DocumentDisplay::None => Display::None,
            }
        },
        direction: match style.text.direction {
            TextDirection::Rtl => TaffyDirection::Rtl,
            TextDirection::Auto | TextDirection::Ltr => TaffyDirection::Ltr,
        },
        flex_direction: match style.direction {
            DocumentDirection::Row => FlexDirection::Row,
            DocumentDirection::Column => FlexDirection::Column,
        },
        flex_wrap: match style.flex_wrap {
            DocumentFlexWrap::NoWrap => TaffyFlexWrap::NoWrap,
            DocumentFlexWrap::Wrap => TaffyFlexWrap::Wrap,
            DocumentFlexWrap::WrapReverse => TaffyFlexWrap::WrapReverse,
            DocumentFlexWrap::Balance => TaffyFlexWrap::Balance,
            DocumentFlexWrap::BalanceReverse => TaffyFlexWrap::BalanceReverse,
        },
        flex_line_count: style.flex_line_count,
        box_sizing: match style.box_sizing {
            DocumentBoxSizing::BorderBox => TaffyBoxSizing::BorderBox,
            DocumentBoxSizing::ContentBox => TaffyBoxSizing::ContentBox,
        },
        float: match style.float {
            DocumentFloat::None => TaffyFloat::None,
            DocumentFloat::Left => TaffyFloat::Left,
            DocumentFloat::Right => TaffyFloat::Right,
        },
        clear: match style.clear {
            DocumentClear::None => TaffyClear::None,
            DocumentClear::Left => TaffyClear::Left,
            DocumentClear::Right => TaffyClear::Right,
            DocumentClear::Both => TaffyClear::Both,
        },
        justify_content: content_align(style.justify),
        align_content: style
            .align_content
            .map(align_content)
            .unwrap_or(TaffyAlignContent::NORMAL),
        align_items: align_items(style.align),
        align_self: align_self(style.align_self),
        justify_items: style
            .justify_items
            .map(align_items)
            .unwrap_or(TaffyAlignItems::NORMAL),
        justify_self: align_self(style.justify_self),
        gap: TaffySize {
            width: taffy::style::LengthPercentage::length(style.column_gap.unwrap_or(style.gap)),
            height: taffy::style::LengthPercentage::length(style.row_gap.unwrap_or(style.gap)),
        },
        aspect_ratio: style.aspect_ratio,
        size: TaffySize {
            width: anchored_dimension(style.width, style.anchors.width.as_ref()),
            height: anchored_dimension(style.height, style.anchors.height.as_ref()),
        },
        min_size: TaffySize {
            width: anchored_auto_dimension(style.min_width, style.anchors.min_width.as_ref()),
            height: anchored_auto_dimension(style.min_height, style.anchors.min_height.as_ref()),
        },
        max_size: TaffySize {
            width: anchored_auto_dimension(style.max_width, style.anchors.max_width.as_ref()),
            height: anchored_auto_dimension(style.max_height, style.anchors.max_height.as_ref()),
        },
        padding: TaffyRect {
            left: taffy::style::LengthPercentage::length(style.padding.left),
            right: taffy::style::LengthPercentage::length(style.padding.right),
            top: taffy::style::LengthPercentage::length(style.padding.top),
            bottom: taffy::style::LengthPercentage::length(style.padding.bottom),
        },
        border: TaffyRect {
            left: taffy::style::LengthPercentage::length(style.border_width.left),
            right: taffy::style::LengthPercentage::length(style.border_width.right),
            top: taffy::style::LengthPercentage::length(style.border_width.top),
            bottom: taffy::style::LengthPercentage::length(style.border_width.bottom),
        },
        margin: TaffyRect {
            left: taffy::style::LengthPercentageAuto::length(style.margin.left),
            right: taffy::style::LengthPercentageAuto::length(style.margin.right),
            top: taffy::style::LengthPercentageAuto::length(style.margin.top),
            bottom: taffy::style::LengthPercentageAuto::length(style.margin.bottom),
        },
        flex_basis: dimension(style.flex_basis),
        flex_grow: style.flex_grow,
        flex_shrink: style.flex_shrink,
        position: match style.position {
            DocumentPosition::Relative => Position::Relative,
            DocumentPosition::Absolute => Position::Absolute,
            DocumentPosition::Fixed => Position::Fixed,
            DocumentPosition::Sticky => Position::Relative,
        },
        inset: if style.position == DocumentPosition::Sticky {
            TaffyRect {
                left: LengthPercentageAuto::auto(),
                right: LengthPercentageAuto::auto(),
                top: LengthPercentageAuto::auto(),
                bottom: LengthPercentageAuto::auto(),
            }
        } else {
            TaffyRect {
                left: anchored_inset(style.inset.left, style.anchors.left.as_ref()),
                right: anchored_inset(style.inset.right, style.anchors.right.as_ref()),
                top: anchored_inset(style.inset.top, style.anchors.top.as_ref()),
                bottom: anchored_inset(style.inset.bottom, style.anchors.bottom.as_ref()),
            }
        },
        overflow: TaffyPoint {
            x: overflow(style.overflow),
            y: overflow(style.overflow),
        },
        grid_template_columns: if style.grid_subgrid_columns {
            vec![
                GridTemplateComponent::Single(TrackSizingFunction {
                    min: MinTrackSizingFunction::auto(),
                    max: MaxTrackSizingFunction::auto(),
                });
                placement_span(style.grid_column.start, style.grid_column.end)
            ]
        } else {
            grid_template_components(&style.grid_template_columns)
        },
        grid_template_rows: if style.grid_subgrid_rows {
            vec![
                GridTemplateComponent::Single(TrackSizingFunction {
                    min: MinTrackSizingFunction::auto(),
                    max: MaxTrackSizingFunction::auto(),
                });
                placement_span(style.grid_row.start, style.grid_row.end)
            ]
        } else {
            grid_template_components(&style.grid_template_rows)
        },
        grid_auto_columns: style.grid_auto_columns.iter().map(track_sizing).collect(),
        grid_auto_rows: style.grid_auto_rows.iter().map(track_sizing).collect(),
        grid_auto_flow: match style.grid_auto_flow {
            DocumentGridAutoFlow::Row => TaffyGridAutoFlow::Row,
            DocumentGridAutoFlow::Column => TaffyGridAutoFlow::Column,
            DocumentGridAutoFlow::RowDense => TaffyGridAutoFlow::RowDense,
            DocumentGridAutoFlow::ColumnDense => TaffyGridAutoFlow::ColumnDense,
        },
        grid_column,
        grid_row,
        grid_template_areas: (!style.grid_template_areas.is_empty())
            .then(|| grid_template_areas(&style.grid_template_areas)),
        ..Default::default()
    }
}

fn grid_template_areas(areas: &DocumentGridTemplateAreas) -> TaffyGridTemplateAreas<String> {
    TaffyGridTemplateAreas {
        areas: areas
            .areas
            .iter()
            .map(|area| TaffyGridTemplateArea {
                name: area.name.clone(),
                row_start: area.row_start,
                row_end: area.row_end,
                column_start: area.column_start,
                column_end: area.column_end,
            })
            .collect(),
        row_count: areas.row_count,
        column_count: areas.column_count,
    }
}

fn content_align(value: DocumentJustify) -> TaffyAlignContent {
    match value {
        DocumentJustify::Start => TaffyAlignContent::START,
        DocumentJustify::Center => TaffyAlignContent::CENTER,
        DocumentJustify::End => TaffyAlignContent::END,
        DocumentJustify::Stretch => TaffyAlignContent::STRETCH,
        DocumentJustify::SpaceBetween => TaffyAlignContent::SPACE_BETWEEN,
        DocumentJustify::SpaceAround => TaffyAlignContent::SPACE_AROUND,
        DocumentJustify::SpaceEvenly => TaffyAlignContent::SPACE_EVENLY,
    }
}

fn align_content(value: DocumentAlignContent) -> TaffyAlignContent {
    match value {
        DocumentAlignContent::Start => TaffyAlignContent::START,
        DocumentAlignContent::Center => TaffyAlignContent::CENTER,
        DocumentAlignContent::End => TaffyAlignContent::END,
        DocumentAlignContent::Stretch => TaffyAlignContent::STRETCH,
        DocumentAlignContent::SpaceBetween => TaffyAlignContent::SPACE_BETWEEN,
        DocumentAlignContent::SpaceAround => TaffyAlignContent::SPACE_AROUND,
        DocumentAlignContent::SpaceEvenly => TaffyAlignContent::SPACE_EVENLY,
    }
}

fn align_items(value: DocumentAlign) -> TaffyAlignItems {
    match value {
        DocumentAlign::Start => TaffyAlignItems::START,
        DocumentAlign::Center => TaffyAlignItems::CENTER,
        DocumentAlign::End => TaffyAlignItems::END,
        DocumentAlign::Stretch => TaffyAlignItems::STRETCH,
        DocumentAlign::Baseline => TaffyAlignItems::BASELINE,
    }
}

fn align_self(value: Option<DocumentAlignSelf>) -> Option<TaffyAlignItems> {
    match value? {
        DocumentAlignSelf::Auto => None,
        DocumentAlignSelf::Start => Some(TaffyAlignItems::START),
        DocumentAlignSelf::Center => Some(TaffyAlignItems::CENTER),
        DocumentAlignSelf::End => Some(TaffyAlignItems::END),
        DocumentAlignSelf::Stretch => Some(TaffyAlignItems::STRETCH),
        DocumentAlignSelf::Baseline => Some(TaffyAlignItems::BASELINE),
    }
}

fn grid_template_components(tracks: &[GridTrack]) -> Vec<GridTemplateComponent<String>> {
    tracks
        .iter()
        .map(|track| match track {
            GridTrack::Repeat { count, tracks } => {
                GridTemplateComponent::Repeat(GridTemplateRepetition {
                    count: match count {
                        GridRepeat::Count(count) => RepetitionCount::Count(*count),
                        GridRepeat::AutoFill => RepetitionCount::AutoFill,
                        GridRepeat::AutoFit => RepetitionCount::AutoFit,
                    },
                    tracks: tracks.iter().map(track_sizing).collect(),
                    line_names: Vec::new(),
                })
            }
            other => GridTemplateComponent::Single(track_sizing(other)),
        })
        .collect()
}

fn track_sizing(track: &GridTrack) -> TrackSizingFunction {
    match track {
        GridTrack::Breadth(breadth) => TrackSizingFunction {
            min: track_minimum(*breadth),
            max: track_maximum(*breadth),
        },
        GridTrack::MinMax(minimum, maximum) => TrackSizingFunction {
            min: track_minimum(*minimum),
            max: track_maximum(*maximum),
        },
        GridTrack::Repeat { .. } => {
            panic!("a grid repeat is not valid in grid_auto_columns or grid_auto_rows")
        }
    }
}

fn track_minimum(breadth: GridTrackBreadth) -> MinTrackSizingFunction {
    match breadth {
        GridTrackBreadth::Auto | GridTrackBreadth::Fraction(_) => MinTrackSizingFunction::auto(),
        GridTrackBreadth::MinContent => MinTrackSizingFunction::min_content(),
        GridTrackBreadth::MaxContent => MinTrackSizingFunction::max_content(),
        GridTrackBreadth::Length(length) => MinTrackSizingFunction::length(length),
        GridTrackBreadth::Percent(percent) => MinTrackSizingFunction::percent(percent / 100.0),
    }
}

fn track_maximum(breadth: GridTrackBreadth) -> MaxTrackSizingFunction {
    match breadth {
        GridTrackBreadth::Auto => MaxTrackSizingFunction::auto(),
        GridTrackBreadth::MinContent => MaxTrackSizingFunction::min_content(),
        GridTrackBreadth::MaxContent => MaxTrackSizingFunction::max_content(),
        GridTrackBreadth::Length(length) => MaxTrackSizingFunction::length(length),
        GridTrackBreadth::Percent(percent) => MaxTrackSizingFunction::percent(percent / 100.0),
        GridTrackBreadth::Fraction(fraction) => MaxTrackSizingFunction::fr(fraction),
    }
}

fn grid_placement(placement: DocumentGridPlacement) -> TaffyGridPlacement {
    match placement {
        DocumentGridPlacement::Auto => TaffyGridPlacement::Auto,
        DocumentGridPlacement::Line(line) => TaffyGridPlacement::Line(line.into()),
        DocumentGridPlacement::Span(span) => TaffyGridPlacement::Span(span),
    }
}

fn grid_axis(axis: DocumentGridAxisPlacement) -> TaffyLine<TaffyGridPlacement> {
    TaffyLine {
        start: grid_placement(axis.start),
        end: grid_placement(axis.end),
    }
}

fn overflow(value: DocumentOverflow) -> Overflow {
    match value {
        DocumentOverflow::Visible => Overflow::Visible,
        DocumentOverflow::Hidden => Overflow::Hidden,
        DocumentOverflow::Scroll => Overflow::Scroll,
    }
}

fn dimension(value: DocumentDimension) -> Dimension {
    match value {
        DocumentDimension::Auto => Dimension::auto(),
        DocumentDimension::Length(length) => Dimension::length(length),
        DocumentDimension::Percent(percent) => Dimension::percent(percent / 100.0),
        DocumentDimension::MinContent => Dimension::min_content(),
        DocumentDimension::MaxContent => Dimension::max_content(),
        DocumentDimension::FitContent => Dimension::fit_content(),
        DocumentDimension::FitContentPx(limit) => Dimension::fit_content_px(limit),
        DocumentDimension::FitContentPercent(limit) => {
            Dimension::fit_content_percent(limit / 100.0)
        }
        DocumentDimension::Stretch => Dimension::stretch(),
        DocumentDimension::Content => Dimension::content(),
    }
}

fn fallback_dimension(value: CssLength) -> Dimension {
    let (px, percent) = value.components();
    if percent != 0.0 {
        Dimension::percent(percent / 100.0)
    } else {
        Dimension::length(px)
    }
}

fn fallback_inset(value: CssLength) -> LengthPercentageAuto {
    let (px, percent) = value.components();
    if percent == 0.0 {
        LengthPercentageAuto::length(px)
    } else {
        LengthPercentageAuto::percent(percent / 100.0)
    }
}

fn anchored_dimension(value: DocumentDimension, anchor: Option<&AnchorSizeFunction>) -> Dimension {
    match anchor {
        None => dimension(value),
        Some(anchor) => anchor
            .fallback
            .map_or_else(Dimension::auto, fallback_dimension),
    }
}

fn anchored_auto_dimension(
    value: DocumentDimension,
    anchor: Option<&AnchorSizeFunction>,
) -> LengthPercentageAuto {
    match anchor {
        None => dimension_auto(value),
        Some(anchor) => anchor
            .fallback
            .map_or_else(LengthPercentageAuto::auto, fallback_inset),
    }
}

fn anchored_inset(value: DocumentDimension, anchor: Option<&AnchorLength>) -> LengthPercentageAuto {
    match anchor {
        None => dimension_auto(value),
        Some(anchor) => {
            let fallback = match anchor {
                AnchorLength::Anchor(function) => function.fallback,
                AnchorLength::Size(function) => function.fallback,
            };
            fallback.map_or_else(LengthPercentageAuto::auto, fallback_inset)
        }
    }
}

fn dimension_auto(value: DocumentDimension) -> LengthPercentageAuto {
    match value {
        DocumentDimension::Auto => LengthPercentageAuto::auto(),
        DocumentDimension::Length(length) => LengthPercentageAuto::length(length),
        DocumentDimension::Percent(percent) => LengthPercentageAuto::percent(percent / 100.0),
        DocumentDimension::MinContent
        | DocumentDimension::MaxContent
        | DocumentDimension::FitContent
        | DocumentDimension::FitContentPx(_)
        | DocumentDimension::FitContentPercent(_)
        | DocumentDimension::Stretch
        | DocumentDimension::Content => {
            panic!("an intrinsic dimension keyword applies to width, height or flex_basis")
        }
    }
}

pub fn text_format_with_patch(style: &TextStyle, patch: &TextStylePatch) -> TextFormat {
    let mut patched = style.clone();
    patch.apply(&mut patched);
    text_format(&patched)
}

fn shape_request(resolved: &ResolvedNode, max_width: Option<f32>) -> spes_text::ShapeRequest {
    let spans = if resolved.spans.is_empty() {
        vec![(
            resolved.text.clone().unwrap_or_default(),
            text_format(&resolved.style.text),
        )]
    } else {
        resolved
            .spans
            .iter()
            .map(|span| {
                (
                    span.text.clone(),
                    text_format_with_patch(&resolved.style.text, &span.style),
                )
            })
            .collect()
    };
    spes_text::ShapeRequest {
        spans,
        max_width,
        max_lines: resolved.style.text.max_lines,
        overflow: text_overflow(resolved.style.text.overflow),
    }
}

fn text_overflow(overflow: spes_document::TextOverflow) -> TextOverflow {
    match overflow {
        spes_document::TextOverflow::Clip => TextOverflow::Clip,
        spes_document::TextOverflow::Ellipsis => TextOverflow::Ellipsis,
    }
}

pub fn text_format(style: &TextStyle) -> TextFormat {
    let mut transform_tokens = Vec::new();
    if style.transform.uppercase() {
        transform_tokens.push("uppercase");
    }
    if style.transform.lowercase() {
        transform_tokens.push("lowercase");
    }
    if style.transform.capitalize() {
        transform_tokens.push("capitalize");
    }
    if style.transform.full_width() {
        transform_tokens.push("full-width");
    }
    if style.transform.full_size_kana() {
        transform_tokens.push("full-size-kana");
    }
    TextFormat {
        transform: if transform_tokens.is_empty() {
            spes_text::TextTransform::NONE
        } else {
            spes_text::TextTransform::from_tokens(&transform_tokens)
        },
        family: style.family.clone(),
        size: style.size,
        line_height: style.line_height,
        weight: style.weight,
        style: match style.style {
            FontStyle::Normal => spes_text::FontStyle::Normal,
            FontStyle::Italic => spes_text::FontStyle::Italic,
            FontStyle::Oblique => spes_text::FontStyle::Oblique,
        },
        stretch: match style.stretch {
            FontStretch::UltraCondensed => spes_text::FontStretch::UltraCondensed,
            FontStretch::ExtraCondensed => spes_text::FontStretch::ExtraCondensed,
            FontStretch::Condensed => spes_text::FontStretch::Condensed,
            FontStretch::SemiCondensed => spes_text::FontStretch::SemiCondensed,
            FontStretch::Normal => spes_text::FontStretch::Normal,
            FontStretch::SemiExpanded => spes_text::FontStretch::SemiExpanded,
            FontStretch::Expanded => spes_text::FontStretch::Expanded,
            FontStretch::ExtraExpanded => spes_text::FontStretch::ExtraExpanded,
            FontStretch::UltraExpanded => spes_text::FontStretch::UltraExpanded,
        },
        features: style
            .features
            .iter()
            .map(|feature| spes_text::FontFeature {
                tag: feature.tag,
                value: feature.value,
            })
            .collect(),
        variations: style
            .variations
            .iter()
            .map(|variation| spes_text::FontVariation::new(variation.tag, variation.value))
            .collect(),
        color: Some(style.color),
        decoration: spes_text::TextDecoration {
            underline: match style.decoration.underline {
                UnderlineStyle::None => spes_text::UnderlineStyle::None,
                UnderlineStyle::Single => spes_text::UnderlineStyle::Single,
                UnderlineStyle::Double => spes_text::UnderlineStyle::Double,
            },
            strikethrough: style.decoration.strikethrough,
            overline: style.decoration.overline,
        },
        decoration_color: style.decoration_color,
        wrap: match style.wrap {
            TextWrap::None => spes_text::TextWrap::None,
            TextWrap::Word => spes_text::TextWrap::Word,
            TextWrap::Glyph => spes_text::TextWrap::Glyph,
            TextWrap::WordOrGlyph => spes_text::TextWrap::WordOrGlyph,
            TextWrap::Balance => spes_text::TextWrap::Balance,
            TextWrap::Pretty => spes_text::TextWrap::Pretty,
        },
        align: match style.align {
            TextAlign::Left => spes_text::TextAlign::Left,
            TextAlign::Center => spes_text::TextAlign::Center,
            TextAlign::Right => spes_text::TextAlign::Right,
            TextAlign::Justify => spes_text::TextAlign::Justify,
        },
        direction: match style.direction {
            spes_document::TextDirection::Auto => spes_text::TextDirection::Auto,
            spes_document::TextDirection::Ltr => spes_text::TextDirection::Ltr,
            spes_document::TextDirection::Rtl => spes_text::TextDirection::Rtl,
        },
        letter_spacing: style.letter_spacing,
        word_spacing: style.word_spacing,
        indent: spes_text::TextIndent {
            amount: style.indent.amount,
            each_line: style.indent.each_line,
            hanging: style.indent.hanging,
        },
        overflow_wrap: match style.overflow_wrap {
            DocumentOverflowWrap::Auto => spes_text::TextOverflowWrap::Auto,
            DocumentOverflowWrap::Normal => spes_text::TextOverflowWrap::Normal,
            DocumentOverflowWrap::Anywhere => spes_text::TextOverflowWrap::Anywhere,
            DocumentOverflowWrap::BreakWord => spes_text::TextOverflowWrap::BreakWord,
        },
        word_break: match style.word_break {
            DocumentWordBreak::Auto => spes_text::TextWordBreak::Auto,
            DocumentWordBreak::Normal => spes_text::TextWordBreak::Normal,
            DocumentWordBreak::BreakAll => spes_text::TextWordBreak::BreakAll,
            DocumentWordBreak::KeepAll => spes_text::TextWordBreak::KeepAll,
        },
        line_break: match style.line_break {
            DocumentLineBreak::Auto => spes_text::TextLineBreak::Auto,
            DocumentLineBreak::Loose => spes_text::TextLineBreak::Loose,
            DocumentLineBreak::Normal => spes_text::TextLineBreak::Normal,
            DocumentLineBreak::Strict => spes_text::TextLineBreak::Strict,
            DocumentLineBreak::Anywhere => spes_text::TextLineBreak::Anywhere,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spes_data::{Store, Template};
    use spes_document::parse_document;

    fn compute(
        layout: &mut LayoutEngine,
        document: &Document,
        resolved: &HashMap<NodeId, ResolvedNode>,
        text: &mut TextEngine,
        viewport: Size,
    ) -> HashMap<NodeId, Rect> {
        layout.compute(document, resolved, text, viewport).clone()
    }

    #[test]
    fn lays_out_flex_column_with_gap_and_padding() {
        let file = parse_document(
            r##"
            [ui]
            name = "root"
            direction = "column"
            width = 200
            height = 200
            padding = 10
            gap = 5

            [[ui.children]]
            name = "first"
            height = 40

            [[ui.children]]
            name = "second"
            height = 30
            "##,
        );
        let store = Store::new(file.data);
        let resolved = file.document.resolve(&store);
        let mut text = TextEngine::new();
        let mut layout = LayoutEngine::new();
        let rects = layout.rebuild(
            &file.document,
            &resolved,
            &mut text,
            Size::new(200.0, 200.0),
        );
        let root = rects[&file.document.root()];
        assert_eq!(root, Rect::new(0.0, 0.0, 200.0, 200.0));
        let first = rects[&file.document.find("first").unwrap()];
        let second = rects[&file.document.find("second").unwrap()];
        assert_eq!(first, Rect::new(10.0, 10.0, 180.0, 40.0));
        assert_eq!(second, Rect::new(10.0, 55.0, 180.0, 30.0));
    }

    #[test]
    fn measures_text_nodes() {
        let file = parse_document(
            r##"
            [ui]
            direction = "column"
            width = 100

            [[ui.children]]
            name = "label"
            text = "hello"
            font_size = 20
            "##,
        );
        let store = Store::new(file.data);
        let resolved = file.document.resolve(&store);
        let mut text = TextEngine::new();
        let mut layout = LayoutEngine::new();
        let rects = layout.rebuild(
            &file.document,
            &resolved,
            &mut text,
            Size::new(100.0, 100.0),
        );
        let label = rects[&file.document.find("label").unwrap()];
        assert!(label.size.width > 0.0);
        assert!(label.size.height > 0.0);
    }

    #[test]
    fn hidden_nodes_do_not_occupy_space() {
        let file = parse_document(
            r##"
            [data]
            show = false

            [ui]
            direction = "column"
            width = 100
            height = 100

            [[ui.children]]
            name = "hidden"
            visible = "{show}"
            height = 50

            [[ui.children]]
            name = "visible"
            height = 20
            "##,
        );
        let store = Store::new(file.data);
        let resolved = file.document.resolve(&store);
        let mut text = TextEngine::new();
        let mut layout = LayoutEngine::new();
        let rects = layout.rebuild(
            &file.document,
            &resolved,
            &mut text,
            Size::new(100.0, 100.0),
        );
        let hidden = rects[&file.document.find("hidden").unwrap()];
        let visible = rects[&file.document.find("visible").unwrap()];
        assert_eq!(hidden.size, Size::ZERO);
        assert_eq!(visible.origin, Point::new(0.0, 0.0));
    }

    #[test]
    fn incremental_updates_reuse_cached_layout() {
        let file = parse_document(
            r##"
            [ui]
            direction = "column"
            width = 100
            height = 100

            [[ui.children]]
            name = "first"
            height = 30
            background = "#ff0000"

            [[ui.children]]
            name = "second"
            text = "hello"
            height = 20
            "##,
        );
        let store = Store::new(file.data);
        let mut resolved = file.document.resolve(&store);
        let mut text = TextEngine::new();
        let mut layout = LayoutEngine::new();
        let mut document = file.document;
        layout.rebuild(&document, &resolved, &mut text, Size::new(100.0, 100.0));
        let first = document.find("first").unwrap();
        let second = document.find("second").unwrap();
        let mut style = resolved[&first].style.clone();
        style.background = spes_document::Background::none();
        resolved.get_mut(&first).unwrap().style = style;
        assert!(!layout.update_node(&resolved, first, false));
        assert!(!layout.node_dirty(first));

        let mut style = resolved[&second].style.clone();
        style.height = DocumentDimension::Length(60.0);
        resolved.get_mut(&second).unwrap().style = style;
        assert!(layout.update_node(&resolved, second, false));
        assert!(layout.node_dirty(second));
        let rects = compute(
            &mut layout,
            &document,
            &resolved,
            &mut text,
            Size::new(100.0, 100.0),
        );
        assert_eq!(rects[&second].origin.y, 30.0);
        assert!(!layout.node_dirty(second));

        let added = document.add_node(
            document.root(),
            spes_document::Node::new_text(Some("third".into()), Template::literal("new")),
        );
        resolved.insert(added, document.node(added).resolve(&store));
        layout.insert_node(&document, &resolved, added, document.root());
        let rects = compute(
            &mut layout,
            &document,
            &resolved,
            &mut text,
            Size::new(100.0, 100.0),
        );
        assert!(rects.contains_key(&added));
    }

    #[test]
    fn maps_text_direction_into_layout_style() {
        let file = parse_document(
            r##"
            [ui]
            width = 160
            height = 40

            [[ui.children]]
            name = "rtl"
            text = "abc"
            text_direction = "rtl"
            text_align = "left"
            font_size = 20
            "##,
        );
        let store = Store::new(file.data);
        let resolved = file.document.resolve(&store);
        let rtl = file.document.find("rtl").unwrap();
        assert_eq!(
            resolved[&rtl].style.text.direction,
            spes_document::TextDirection::Rtl
        );
        let format = text_format(&resolved[&rtl].style.text);
        assert_eq!(format.direction, spes_text::TextDirection::Rtl);
    }

    #[test]
    fn lays_out_grid_templates_placements_and_gaps() {
        let file = parse_document(
            r##"
            [ui]
            name = "root"
            width = 320
            height = 200
            display = "grid"
            grid_template_columns = ["100", "1fr"]
            grid_template_rows = ["50", "1fr"]
            column_gap = 10
            row_gap = 20

            [[ui.children]]
            name = "a"
            grid_column = "1"
            grid_row = "1"

            [[ui.children]]
            name = "b"
            grid_column = "2"
            grid_row = "1"

            [[ui.children]]
            name = "wide"
            grid_column = "1 / 3"
            grid_row = "2"
            "##,
        );
        let store = Store::new(file.data);
        let resolved = file.document.resolve(&store);
        let mut text = TextEngine::new();
        let mut layout = LayoutEngine::new();
        let rects = layout.rebuild(
            &file.document,
            &resolved,
            &mut text,
            Size::new(320.0, 200.0),
        );
        let a = rects[&file.document.find("a").unwrap()];
        let b = rects[&file.document.find("b").unwrap()];
        let wide = rects[&file.document.find("wide").unwrap()];
        assert_eq!(a, Rect::new(0.0, 0.0, 100.0, 50.0));
        assert_eq!(b, Rect::new(110.0, 0.0, 210.0, 50.0));
        assert_eq!(wide, Rect::new(0.0, 70.0, 320.0, 130.0));
    }

    #[test]
    fn lays_out_grid_template_areas_and_named_area_placement() {
        let file = parse_document(
            r##"
            [ui]
            name = "root"
            width = 320
            height = 200
            display = "grid"
            grid_template_columns = ["100", "1fr"]
            grid_template_rows = ["40", "1fr"]
            grid_template_areas = ["header header", "sidebar main"]

            [[ui.children]]
            name = "header"
            grid_area = "header"

            [[ui.children]]
            name = "sidebar"
            grid_area = "sidebar"

            [[ui.children]]
            name = "main"
            grid_area = "main"
            "##,
        );
        let store = Store::new(file.data);
        let resolved = file.document.resolve(&store);
        let mut text = TextEngine::new();
        let mut layout = LayoutEngine::new();
        let rects = layout.rebuild(
            &file.document,
            &resolved,
            &mut text,
            Size::new(320.0, 200.0),
        );
        let header = rects[&file.document.find("header").unwrap()];
        let sidebar = rects[&file.document.find("sidebar").unwrap()];
        let main = rects[&file.document.find("main").unwrap()];
        assert_eq!(header, Rect::new(0.0, 0.0, 320.0, 40.0));
        assert_eq!(sidebar, Rect::new(0.0, 40.0, 100.0, 160.0));
        assert_eq!(main, Rect::new(100.0, 40.0, 220.0, 160.0));
    }

    #[test]
    #[should_panic(expected = "forms a rectangle")]
    fn rejects_non_rectangular_grid_areas() {
        parse_document(
            r##"
            [ui]
            display = "grid"
            grid_template_areas = ["a a", "a b"]
            "##,
        );
    }

    #[test]
    fn wraps_flex_items_with_separate_gaps_and_self_alignment() {
        let file = parse_document(
            r##"
            [ui]
            name = "root"
            width = 150
            height = 120
            display = "flex"
            flex_wrap = "wrap"
            align = "start"
            align_content = "start"
            column_gap = 10
            row_gap = 5

            [[ui.children]]
            name = "a"
            width = 60
            height = 30

            [[ui.children]]
            name = "b"
            width = 60
            height = 30

            [[ui.children]]
            name = "c"
            width = 60
            height = 30

            [[ui.children]]
            name = "d"
            width = 60
            height = 30
            "##,
        );
        let store = Store::new(file.data);
        let resolved = file.document.resolve(&store);
        let mut text = TextEngine::new();
        let mut layout = LayoutEngine::new();
        let rects = layout.rebuild(
            &file.document,
            &resolved,
            &mut text,
            Size::new(150.0, 120.0),
        );
        let a = rects[&file.document.find("a").unwrap()];
        let b = rects[&file.document.find("b").unwrap()];
        let c = rects[&file.document.find("c").unwrap()];
        let d = rects[&file.document.find("d").unwrap()];
        assert_eq!(a, Rect::new(0.0, 0.0, 60.0, 30.0));
        assert_eq!(b, Rect::new(70.0, 0.0, 60.0, 30.0));
        assert_eq!(c, Rect::new(0.0, 35.0, 60.0, 30.0));
        assert_eq!(d, Rect::new(70.0, 35.0, 60.0, 30.0));
    }

    #[test]
    fn applies_aspect_ratio_and_self_justification() {
        let file = parse_document(
            r##"
            [ui]
            name = "root"
            width = 200
            height = 100
            justify = "start"
            align = "start"

            [[ui.children]]
            name = "ratio"
            width = 80
            aspect_ratio = 2

            [[ui.children]]
            name = "centered"
            width = 40
            height = 20
            align_self = "center"
            "##,
        );
        let store = Store::new(file.data);
        let resolved = file.document.resolve(&store);
        let mut text = TextEngine::new();
        let mut layout = LayoutEngine::new();
        let rects = layout.rebuild(
            &file.document,
            &resolved,
            &mut text,
            Size::new(200.0, 100.0),
        );
        let ratio = rects[&file.document.find("ratio").unwrap()];
        assert_eq!(ratio.size, Size::new(80.0, 40.0));
        let centered = rects[&file.document.find("centered").unwrap()];
        assert_eq!(centered.origin.x, 80.0);
        assert_eq!(centered.origin.y, 40.0);
    }

    #[test]
    fn fixed_nodes_anchor_to_viewport_and_escape_scrolling() {
        let file = parse_document(
            r##"
            [ui]
            name = "root"
            width = 200
            height = 120
            overflow = "scroll"
            direction = "column"

            [[ui.children]]
            name = "content"
            width = "100%"
            height = 400
            flex_shrink = 0
            direction = "column"

            [[ui.children.children]]
            name = "marker"
            width = 20
            height = 20
            background = "#ff0000"

            [[ui.children.children]]
            name = "fixed"
            position = "fixed"
            right = 10
            bottom = 10
            width = 40
            height = 20
            background = "#00ff00"
            "##,
        );
        let store = Store::new(file.data);
        let resolved = file.document.resolve(&store);
        let mut text = TextEngine::new();
        let mut layout = LayoutEngine::new();
        let viewport = Size::new(200.0, 120.0);
        layout.rebuild(&file.document, &resolved, &mut text, viewport);
        let marker = file.document.find("marker").unwrap();
        let fixed = file.document.find("fixed").unwrap();
        assert_eq!(layout.rect(marker), Some(&Rect::new(0.0, 0.0, 20.0, 20.0)));
        assert_eq!(
            layout.rect(fixed),
            Some(&Rect::new(150.0, 90.0, 40.0, 20.0))
        );
        layout.set_scroll_offset(file.document.root(), Point::new(0.0, 50.0));
        layout.refresh_scrolled(&file.document);
        assert_eq!(
            layout.rect(marker),
            Some(&Rect::new(0.0, -50.0, 20.0, 20.0))
        );
        assert_eq!(
            layout.rect(fixed),
            Some(&Rect::new(150.0, 90.0, 40.0, 20.0))
        );
        layout.compute(
            &file.document,
            &resolved,
            &mut text,
            Size::new(300.0, 160.0),
        );
        assert_eq!(
            layout.rect(fixed),
            Some(&Rect::new(250.0, 130.0, 40.0, 20.0))
        );
    }

    #[test]
    fn box_sizing_float_clear_and_balanced_flex_layouts() {
        let file = parse_document(
            r##"
            [ui]
            name = "root"
            width = 240
            height = 400
            display = "flex"
            direction = "column"
            align = "start"

            [[ui.children]]
            name = "content_box"
            width = 80
            height = 30
            padding = { top = 10, right = 5, bottom = 10, left = 5 }
            border_width = 4
            box_sizing = "content_box"

            [[ui.children]]
            name = "border_box"
            width = 80
            height = 30
            padding = { top = 10, right = 5, bottom = 10, left = 5 }
            border_width = 4

            [[ui.children]]
            name = "block"
            display = "block"
            width = 200
            height = 80

            [[ui.children.children]]
            name = "float"
            float = "left"
            width = 60
            height = 40

            [[ui.children.children]]
            name = "flow"
            width = 100
            height = 20

            [[ui.children.children]]
            name = "cleared"
            clear = "left"
            width = 100
            height = 20

            [[ui.children]]
            name = "balanced"
            display = "flex"
            width = 240
            height = 80
            flex_wrap = "balance"
            align = "start"

            [[ui.children.children]]
            name = "item1"
            width = 80
            height = 20

            [[ui.children.children]]
            name = "item2"
            width = 80
            height = 20

            [[ui.children.children]]
            name = "item3"
            width = 80
            height = 20

            [[ui.children.children]]
            name = "item4"
            width = 80
            height = 20
            "##,
        );
        let store = Store::new(file.data);
        let resolved = file.document.resolve(&store);
        let node = |name: &str| file.document.find(name).unwrap();
        assert_eq!(
            resolved[&node("content_box")].style.box_sizing,
            spes_document::BoxSizing::ContentBox
        );
        assert_eq!(
            resolved[&node("float")].style.float,
            spes_document::Float::Left
        );
        assert_eq!(
            resolved[&node("cleared")].style.clear,
            spes_document::Clear::Left
        );
        assert_eq!(
            resolved[&node("balanced")].style.flex_wrap,
            spes_document::FlexWrap::Balance
        );
        let mut text = TextEngine::new();
        let mut layout = LayoutEngine::new();
        let rects = layout.rebuild(
            &file.document,
            &resolved,
            &mut text,
            Size::new(240.0, 400.0),
        );
        assert_eq!(rects[&node("content_box")].size, Size::new(98.0, 58.0));
        assert_eq!(rects[&node("border_box")].size, Size::new(80.0, 30.0));
        let block_rect = rects[&node("block")];
        let float_rect = rects[&node("float")];
        assert_eq!(float_rect.origin, block_rect.origin);
        let flow_rect = rects[&node("flow")];
        assert!(
            flow_rect.origin.x >= block_rect.origin.x + float_rect.size.width
                || flow_rect.origin.y >= float_rect.bottom(),
            "flow block {flow_rect:?} avoids float {float_rect:?}"
        );
        let cleared_rect = rects[&node("cleared")];
        assert!(
            cleared_rect.origin.y >= float_rect.bottom(),
            "cleared block {cleared_rect:?} sits below float {float_rect:?}"
        );
        let item1 = rects[&node("item1")];
        let item2 = rects[&node("item2")];
        let item3 = rects[&node("item3")];
        let item4 = rects[&node("item4")];
        assert_eq!(item1.origin.y, item2.origin.y);
        assert_eq!(item3.origin.y, item4.origin.y);
        assert!(item3.origin.y > item1.origin.y);
    }

    #[test]
    fn intrinsic_dimension_keywords_resolve_to_content_sizes() {
        let file = parse_document(
            r##"
            [ui]
            name = "root"
            width = 200
            height = 120
            display = "flex"
            align = "start"

            [[ui.children]]
            name = "fit"
            width = "fit_content(80px)"
            text = "wrapping text that exceeds the fit content limit"
            font_size = 16

            [[ui.children]]
            name = "fit_percent"
            width = "fit_content(25%)"
            text = "wrapping text that exceeds the fit content limit"
            font_size = 16

            [[ui.children]]
            name = "min"
            width = "min_content"
            text = "alpha betagamma"
            font_size = 16

            [[ui.children]]
            name = "max"
            width = "max_content"
            text = "alpha beta"
            font_size = 16
            "##,
        );
        let store = Store::new(file.data);
        let resolved = file.document.resolve(&store);
        let node = |name: &str| file.document.find(name).unwrap();
        assert_eq!(
            resolved[&node("fit")].style.width,
            spes_document::Dimension::FitContentPx(80.0)
        );
        assert_eq!(
            resolved[&node("fit_percent")].style.width,
            spes_document::Dimension::FitContentPercent(25.0)
        );
        assert_eq!(
            resolved[&node("min")].style.width,
            spes_document::Dimension::MinContent
        );
        assert_eq!(
            resolved[&node("max")].style.width,
            spes_document::Dimension::MaxContent
        );
        let mut text = TextEngine::new();
        let mut layout = LayoutEngine::new();
        let rects = layout.rebuild(
            &file.document,
            &resolved,
            &mut text,
            Size::new(200.0, 120.0),
        );
        let fit = rects[&node("fit")];
        assert!(fit.size.width > 0.0 && fit.size.width <= 80.0, "{fit:?}");
        let fit_percent = rects[&node("fit_percent")];
        assert!(
            fit_percent.size.width > 0.0 && fit_percent.size.width <= 50.0,
            "{fit_percent:?}"
        );
        let min = rects[&node("min")];
        let max = rects[&node("max")];
        assert!(min.size.width > 0.0 && max.size.width > 0.0);
        assert!(max.size.width >= min.size.width, "{max:?} {min:?}");
    }

    #[test]
    fn field_sizing_content_fits_text_placeholder_and_multiline_height() {
        let file = parse_document(
            r##"
            [data]
            short = "ab"
            long = "abcdefghijklmnopqrstuvwxyz"
            empty = ""
            multiline = "first\nsecond\nthird"

            [ui]
            name = "root"
            width = 300
            height = 300
            direction = "column"
            align = "start"

            [[ui.children]]
            name = "short"
            role = "text_input"
            text = "{short}"
            field_sizing = "content"
            font_size = 16

            [[ui.children]]
            name = "long"
            role = "text_input"
            text = "{long}"
            field_sizing = "content"
            max_width = 80
            font_size = 16

            [[ui.children]]
            name = "placeholder"
            role = "text_input"
            text = "{empty}"
            placeholder = "A wide placeholder that exceeds the fixed field default"
            field_sizing = "content"
            font_size = 16

            [[ui.children]]
            name = "plain_placeholder"
            role = "text_input"
            text = "{empty}"
            placeholder = "Wide placeholder"
            font_size = 16

            [[ui.children]]
            name = "multiline"
            role = "multiline_text_input"
            text = "{multiline}"
            field_sizing = "content"
            font_size = 16
            "##,
        );
        let store = Store::new(file.data);
        let resolved = file.document.resolve(&store);
        let node = |name: &str| file.document.find(name).unwrap();
        let mut text = TextEngine::new();
        let mut layout = LayoutEngine::new();
        let rects = layout.rebuild(
            &file.document,
            &resolved,
            &mut text,
            Size::new(300.0, 300.0),
        );
        let short = rects[&node("short")];
        let long = rects[&node("long")];
        let placeholder = rects[&node("placeholder")];
        let plain_placeholder = rects[&node("plain_placeholder")];
        let multiline = rects[&node("multiline")];
        assert!(short.size.width > 0.0, "{short:?}");
        assert!(long.size.width > short.size.width, "{long:?} {short:?}");
        assert!(long.size.width <= 80.0 + 1e-3, "{long:?}");
        assert!(
            placeholder.size.width > plain_placeholder.size.width,
            "{placeholder:?} {plain_placeholder:?}"
        );
        assert!(
            multiline.size.height > short.size.height * 2.0,
            "{multiline:?} {short:?}"
        );
    }

    #[test]
    fn subgrid_shares_parent_columns_and_rows() {
        let file = parse_document(
            r##"
            [ui]
            name = "root"
            width = 300
            height = 100
            display = "grid"
            grid_template_columns = ["100", "1fr", "50"]
            grid_template_rows = ["40", "50"]
            column_gap = 10
            row_gap = 10

            [[ui.children]]
            name = "sub"
            grid_column = "1 / 3"
            grid_row = "1 / 3"
            display = "grid"
            grid_template_columns = "subgrid"
            grid_template_rows = "subgrid"

            [[ui.children.children]]
            name = "first"
            grid_column = "1"
            grid_row = "1"
            background = "#ff0000"

            [[ui.children.children]]
            name = "second"
            grid_column = "2"
            grid_row = "2"
            background = "#00ff00"

            [[ui.children]]
            name = "tail"
            grid_column = "3"
            grid_row = "1 / 3"
            background = "#0000ff"
            "##,
        );
        let store = Store::new(file.data);
        let resolved = file.document.resolve(&store);
        let node = |name: &str| file.document.find(name).unwrap();
        let mut text = TextEngine::new();
        let mut layout = LayoutEngine::new();
        let rects = layout.rebuild(
            &file.document,
            &resolved,
            &mut text,
            Size::new(300.0, 100.0),
        );
        assert_eq!(rects[&node("sub")], Rect::new(0.0, 0.0, 240.0, 100.0));
        assert_eq!(rects[&node("first")], Rect::new(0.0, 0.0, 100.0, 40.0));
        assert_eq!(rects[&node("second")], Rect::new(110.0, 50.0, 130.0, 50.0));
        assert_eq!(rects[&node("tail")], Rect::new(250.0, 0.0, 50.0, 100.0));
    }
}
