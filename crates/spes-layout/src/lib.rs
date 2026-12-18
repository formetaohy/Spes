use spes_document::{
    Align as DocumentAlign, Dimension as DocumentDimension, Direction as DocumentDirection,
    Display as DocumentDisplay, Document, FontStretch, FontStyle, Justify as DocumentJustify,
    NodeId, NodeKind, Overflow as DocumentOverflow, Position as DocumentPosition, ResolvedNode,
    Style, TextAlign, TextStyle, TextStylePatch, TextWrap,
};
use spes_geometry::{Point, Rect, Size};
use spes_text::{TextEngine, TextFormat};
use std::collections::HashMap;
use taffy::TaffyTree;
use taffy::geometry::{Point as TaffyPoint, Rect as TaffyRect, Size as TaffySize};
use taffy::style::{
    AlignContent, AlignItems, AvailableSpace, Dimension, Display, FlexDirection,
    LengthPercentageAuto, Overflow, Position, Style as TaffyStyle,
};

pub struct LayoutEngine {
    tree: TaffyTree<NodeId>,
    nodes: HashMap<NodeId, taffy::NodeId>,
    styles: HashMap<NodeId, TaffyStyle>,
    rects: HashMap<NodeId, Rect>,
    scroll_offsets: HashMap<NodeId, Point>,
    scroll_ranges: HashMap<NodeId, Size>,
    built: bool,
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
            rects: HashMap::new(),
            scroll_offsets: HashMap::new(),
            scroll_ranges: HashMap::new(),
            built: false,
        }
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
        self.rects.clear();
        build_tree(
            &mut self.tree,
            document,
            resolved,
            document.root(),
            &mut self.nodes,
            &mut self.styles,
        );
        self.built = true;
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
        self.sync_children(document, parent);
    }

    pub fn remove_subtree(&mut self, document: &Document, parent: NodeId, subtree: &[NodeId]) {
        assert!(
            self.built,
            "the layout tree is built before incremental updates"
        );
        for id in subtree.iter().rev() {
            if let Some(taffy_id) = self.nodes.remove(id) {
                self.tree
                    .remove(taffy_id)
                    .expect("taffy removes a known node");
            }
            self.styles.remove(id);
            self.rects.remove(id);
            self.scroll_offsets.remove(id);
            self.scroll_ranges.remove(id);
        }
        self.sync_children(document, parent);
    }

    pub fn sync_children(&mut self, document: &Document, parent: NodeId) {
        let parent_taffy = self.nodes[&parent];
        let children: Vec<taffy::NodeId> = document
            .node(parent)
            .children()
            .iter()
            .map(|child| self.nodes[child])
            .collect();
        self.tree
            .set_children(parent_taffy, &children)
            .expect("taffy accepts the document children");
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
            changed = true;
        }
        if text_changed {
            self.tree
                .mark_dirty(taffy_id)
                .expect("taffy marks a known node dirty");
            changed = true;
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
        let root_taffy = self.nodes[&document.root()];
        let available = TaffySize {
            width: AvailableSpace::Definite(viewport.width),
            height: AvailableSpace::Definite(viewport.height),
        };
        self.tree
            .compute_layout_with_measure(
                root_taffy,
                available,
                |inputs, _node_id, context, style| {
                    let document_id =
                        *context.expect("a measured leaf carries its document node id");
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
                    taffy::compute_leaf_layout(
                        inputs,
                        style,
                        |_, _| 0.0,
                        |known, space| {
                            if let (Some(width), Some(height)) = (known.width, known.height) {
                                return TaffySize { width, height };
                            }
                            let max_width = match space.width {
                                AvailableSpace::Definite(width) => Some(width.max(0.0)),
                                AvailableSpace::MinContent => Some(0.0),
                                AvailableSpace::MaxContent => None,
                            };
                            let shaped = if resolved_node.spans.is_empty() {
                                let format = text_format(&resolved_node.style.text);
                                let content = resolved_node.text.as_deref().unwrap_or("");
                                text.shape(content, &format, max_width)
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
                                text.shape_spans(&runs, max_width)
                            };
                            TaffySize {
                                width: shaped.size.width,
                                height: shaped.size.height,
                            }
                        },
                    )
                },
            )
            .expect("the document tree is valid for taffy");
        let mut scroll_ranges = HashMap::new();
        for (id, taffy_id) in &self.nodes {
            let resolved_node = resolved.get(id).expect("every laid out node is resolved");
            if resolved_node.style.overflow == DocumentOverflow::Scroll {
                let layout = self
                    .tree
                    .layout(*taffy_id)
                    .expect("every document node has a taffy layout");
                scroll_ranges.insert(
                    *id,
                    Size::new(layout.scroll_width(), layout.scroll_height()),
                );
            }
        }
        self.scroll_ranges = scroll_ranges;
        self.refresh_rects(document);
        &self.rects
    }

    pub fn refresh_rects(&mut self, document: &Document) {
        assert!(
            self.built,
            "the layout tree is built before collecting rects"
        );
        self.rects.clear();
        collect_rects(
            &self.tree,
            &self.nodes,
            document,
            document.root(),
            Point::ZERO,
            &self.scroll_offsets,
            &mut self.rects,
        );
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
        true
    }

    pub fn scroll_offset(&self, id: NodeId) -> Point {
        self.scroll_offsets.get(&id).copied().unwrap_or(Point::ZERO)
    }

    pub fn scroll_range(&self, id: NodeId) -> Size {
        self.scroll_ranges.get(&id).copied().unwrap_or(Size::ZERO)
    }

    pub fn rects(&self) -> &HashMap<NodeId, Rect> {
        &self.rects
    }

    pub fn rect(&self, id: NodeId) -> Option<&Rect> {
        self.rects.get(&id)
    }

    pub fn node_dirty(&self, id: NodeId) -> bool {
        let taffy_id = self.nodes.get(&id).expect("the node is laid out");
        self.tree
            .dirty(*taffy_id)
            .expect("taffy reports dirtiness for a known node")
    }
}

fn build_tree(
    tree: &mut TaffyTree<NodeId>,
    document: &Document,
    resolved: &HashMap<NodeId, ResolvedNode>,
    id: NodeId,
    mapping: &mut HashMap<NodeId, taffy::NodeId>,
    styles: &mut HashMap<NodeId, TaffyStyle>,
) -> taffy::NodeId {
    let node = document.node(id);
    let resolved_node = resolved.get(&id).expect("every document node is resolved");
    let style = taffy_style(&resolved_node.style, resolved_node.visible);
    styles.insert(id, style.clone());
    let children: Vec<taffy::NodeId> = node
        .children()
        .iter()
        .map(|child| build_tree(tree, document, resolved, *child, mapping, styles))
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

fn collect_rects(
    tree: &TaffyTree<NodeId>,
    mapping: &HashMap<NodeId, taffy::NodeId>,
    document: &Document,
    id: NodeId,
    origin: Point,
    scroll_offsets: &HashMap<NodeId, Point>,
    rects: &mut HashMap<NodeId, Rect>,
) {
    let layout = tree
        .layout(mapping[&id])
        .expect("every document node has a taffy layout");
    let x = origin.x + layout.location.x;
    let y = origin.y + layout.location.y;
    rects.insert(id, Rect::new(x, y, layout.size.width, layout.size.height));
    let offset = scroll_offsets.get(&id).copied().unwrap_or(Point::ZERO);
    let child_origin = Point::new(x - offset.x, y - offset.y);
    for child in document.node(id).children() {
        collect_rects(
            tree,
            mapping,
            document,
            *child,
            child_origin,
            scroll_offsets,
            rects,
        );
    }
}

fn taffy_style(style: &Style, visible: bool) -> TaffyStyle {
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
        flex_direction: match style.direction {
            DocumentDirection::Row => FlexDirection::Row,
            DocumentDirection::Column => FlexDirection::Column,
        },
        justify_content: match style.justify {
            DocumentJustify::Start => AlignContent::START,
            DocumentJustify::Center => AlignContent::CENTER,
            DocumentJustify::End => AlignContent::END,
            DocumentJustify::SpaceBetween => AlignContent::SPACE_BETWEEN,
            DocumentJustify::SpaceAround => AlignContent::SPACE_AROUND,
            DocumentJustify::SpaceEvenly => AlignContent::SPACE_EVENLY,
        },
        align_items: match style.align {
            DocumentAlign::Start => AlignItems::START,
            DocumentAlign::Center => AlignItems::CENTER,
            DocumentAlign::End => AlignItems::END,
            DocumentAlign::Stretch => AlignItems::STRETCH,
        },
        gap: TaffySize {
            width: taffy::style::LengthPercentage::length(style.gap),
            height: taffy::style::LengthPercentage::length(style.gap),
        },
        size: TaffySize {
            width: dimension(style.width),
            height: dimension(style.height),
        },
        min_size: TaffySize {
            width: dimension_auto(style.min_width),
            height: dimension_auto(style.min_height),
        },
        max_size: TaffySize {
            width: dimension_auto(style.max_width),
            height: dimension_auto(style.max_height),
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
        flex_grow: style.flex_grow,
        flex_shrink: style.flex_shrink,
        position: match style.position {
            DocumentPosition::Relative => Position::Relative,
            DocumentPosition::Absolute => Position::Absolute,
        },
        inset: TaffyRect {
            left: dimension_auto(style.inset.left),
            right: dimension_auto(style.inset.right),
            top: dimension_auto(style.inset.top),
            bottom: dimension_auto(style.inset.bottom),
        },
        overflow: TaffyPoint {
            x: overflow(style.overflow),
            y: overflow(style.overflow),
        },
        ..Default::default()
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
    }
}

fn dimension_auto(value: DocumentDimension) -> LengthPercentageAuto {
    match value {
        DocumentDimension::Auto => LengthPercentageAuto::auto(),
        DocumentDimension::Length(length) => LengthPercentageAuto::length(length),
        DocumentDimension::Percent(percent) => LengthPercentageAuto::percent(percent / 100.0),
    }
}

pub fn text_format_with_patch(style: &TextStyle, patch: &TextStylePatch) -> TextFormat {
    let mut patched = style.clone();
    patch.apply(&mut patched);
    text_format(&patched)
}

pub fn text_format(style: &TextStyle) -> TextFormat {
    TextFormat {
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
        wrap: match style.wrap {
            TextWrap::None => spes_text::TextWrap::None,
            TextWrap::Word => spes_text::TextWrap::Word,
            TextWrap::Glyph => spes_text::TextWrap::Glyph,
            TextWrap::WordOrGlyph => spes_text::TextWrap::WordOrGlyph,
        },
        align: match style.align {
            TextAlign::Left => spes_text::TextAlign::Left,
            TextAlign::Center => spes_text::TextAlign::Center,
            TextAlign::Right => spes_text::TextAlign::Right,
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
        style.background = spes_document::Background::None;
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
}
