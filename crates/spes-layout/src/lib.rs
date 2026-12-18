use spes_document::{
    Align as DocumentAlign, Dimension as DocumentDimension, Direction as DocumentDirection,
    Display as DocumentDisplay, Document, Justify as DocumentJustify, NodeId, NodeKind,
    Overflow as DocumentOverflow, Position as DocumentPosition, ResolvedNode, Style, TextAlign,
    TextStyle, TextWrap,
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

#[derive(Default)]
pub struct LayoutEngine {
    rects: HashMap<NodeId, Rect>,
}

impl LayoutEngine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn compute(
        &mut self,
        document: &Document,
        resolved: &HashMap<NodeId, ResolvedNode>,
        text: &mut TextEngine,
        viewport: Size,
    ) -> &HashMap<NodeId, Rect> {
        let mut tree: TaffyTree<NodeId> = TaffyTree::new();
        let mut mapping = HashMap::new();
        let root_taffy = build_tree(&mut tree, document, resolved, document.root(), &mut mapping);
        let available = TaffySize {
            width: AvailableSpace::Definite(viewport.width),
            height: AvailableSpace::Definite(viewport.height),
        };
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
                let format = text_format(&document.node(document_id).style().text);
                let content = resolved
                    .get(&document_id)
                    .and_then(|node| node.text.as_deref())
                    .unwrap_or("");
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
                        let shaped = text.shape(content, &format, max_width);
                        TaffySize {
                            width: shaped.size.width,
                            height: shaped.size.height,
                        }
                    },
                )
            },
        )
        .expect("the document tree is valid for taffy");
        self.rects.clear();
        collect_rects(
            &tree,
            &mapping,
            document,
            document.root(),
            Point::ZERO,
            &mut self.rects,
        );
        &self.rects
    }

    pub fn rect(&self, id: NodeId) -> Option<&Rect> {
        self.rects.get(&id)
    }
}

fn build_tree(
    tree: &mut TaffyTree<NodeId>,
    document: &Document,
    resolved: &HashMap<NodeId, ResolvedNode>,
    id: NodeId,
    mapping: &mut HashMap<NodeId, taffy::NodeId>,
) -> taffy::NodeId {
    let node = document.node(id);
    let visible = resolved
        .get(&id)
        .expect("every document node is resolved")
        .visible;
    let style = taffy_style(node.style(), visible);
    let children: Vec<taffy::NodeId> = node
        .children()
        .iter()
        .map(|child| build_tree(tree, document, resolved, *child, mapping))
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
    rects: &mut HashMap<NodeId, Rect>,
) {
    let layout = tree
        .layout(mapping[&id])
        .expect("every document node has a taffy layout");
    let x = origin.x + layout.location.x;
    let y = origin.y + layout.location.y;
    rects.insert(id, Rect::new(x, y, layout.size.width, layout.size.height));
    for child in document.node(id).children() {
        collect_rects(tree, mapping, document, *child, Point::new(x, y), rects);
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

pub fn text_format(style: &TextStyle) -> TextFormat {
    TextFormat {
        family: style.family.clone(),
        size: style.size,
        line_height: style.line_height,
        weight: style.weight,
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
    use spes_data::Store;
    use spes_document::parse_document;

    fn resolve(document: &Document, store: &Store) -> HashMap<NodeId, ResolvedNode> {
        document
            .preorder()
            .into_iter()
            .map(|id| {
                let node = document.node(id);
                let visible = node.visible().resolve(store).as_bool();
                let text = node.text().map(|template| template.resolve(store));
                (id, ResolvedNode { text, visible })
            })
            .collect()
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
        let resolved = resolve(&file.document, &store);
        let mut text = TextEngine::new();
        let mut layout = LayoutEngine::new();
        let rects = layout.compute(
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
        let resolved = resolve(&file.document, &store);
        let mut text = TextEngine::new();
        let mut layout = LayoutEngine::new();
        let rects = layout.compute(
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
        let resolved = resolve(&file.document, &store);
        let mut text = TextEngine::new();
        let mut layout = LayoutEngine::new();
        let rects = layout.compute(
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
}
