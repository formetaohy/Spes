use crate::document::Document;
use crate::node::{Binding, Node, NodeKind};
use crate::style::{
    Align, Background, Dimension, Direction, Display, GradientDirection, Justify, Overflow,
    Position, Style, TextAlign, TextWrap,
};
use spes_color::Color;
use spes_data::{Template, Value};
use spes_geometry::{Corners, Edges};
use std::collections::BTreeMap;
use toml::Value as Toml;

pub struct DocumentFile {
    pub document: Document,
    pub data: Value,
}

pub fn parse_document(text: &str) -> DocumentFile {
    let parsed: Toml = toml::from_str(text).expect("the document TOML is valid");
    let root = parsed
        .as_table()
        .expect("the document root is a TOML table");
    let data = match root.get("data") {
        Some(value) => Value::from_toml(value.clone()),
        None => Value::Table(BTreeMap::new()),
    };
    let ui = root
        .get("ui")
        .expect("the document defines a [ui] table")
        .as_table()
        .expect("the [ui] entry is a table");
    let document = build_document(ui);
    DocumentFile { document, data }
}

fn build_document(ui: &toml::map::Map<String, Toml>) -> Document {
    let node = parse_node(ui);
    let children = parse_children(ui);
    let mut document = Document::new(node);
    let root = document.root();
    for child in children {
        insert_child(&mut document, root, child);
    }
    document
}

struct ParsedNode {
    node: Node,
    children: Vec<ParsedNode>,
}

fn insert_child(document: &mut Document, parent: crate::node::NodeId, parsed: ParsedNode) {
    let id = document.add_node(parent, parsed.node);
    for child in parsed.children {
        insert_child(document, id, child);
    }
}

fn parse_children(table: &toml::map::Map<String, Toml>) -> Vec<ParsedNode> {
    match table.get("children") {
        None => Vec::new(),
        Some(Toml::Array(items)) => items
            .iter()
            .map(|item| {
                let child = item
                    .as_table()
                    .expect("every entry of children is a node table");
                ParsedNode {
                    node: parse_node(child),
                    children: parse_children(child),
                }
            })
            .collect(),
        Some(other) => panic!("children must be an array of tables, found {other:?}"),
    }
}

const NODE_KEYS: &[&str] = &[
    "name",
    "kind",
    "text",
    "visible",
    "children",
    "display",
    "direction",
    "justify",
    "align",
    "gap",
    "width",
    "height",
    "min_width",
    "max_width",
    "min_height",
    "max_height",
    "padding",
    "margin",
    "border_width",
    "border_color",
    "flex_grow",
    "flex_shrink",
    "position",
    "top",
    "right",
    "bottom",
    "left",
    "overflow",
    "background",
    "radius",
    "color",
    "font_size",
    "line_height",
    "font_family",
    "font_weight",
    "text_align",
    "wrap",
    "pointer",
];

fn parse_node(table: &toml::map::Map<String, Toml>) -> Node {
    for key in table.keys() {
        assert!(
            NODE_KEYS.contains(&key.as_str()),
            "unknown node property {key:?}"
        );
    }
    let name = table
        .get("name")
        .map(|value| value.as_str().expect("name is a string").to_string());
    let kind = match table.get("kind") {
        Some(value) => match value.as_str().expect("kind is a string") {
            "container" | "box" => NodeKind::Container,
            "text" => NodeKind::Text,
            other => panic!("unknown node kind {other:?}"),
        },
        None if table.contains_key("text") => NodeKind::Text,
        None => NodeKind::Container,
    };
    let node = match kind {
        NodeKind::Container => {
            assert!(
                !table.contains_key("text"),
                "a container node cannot carry text"
            );
            Node::new_container(name)
        }
        NodeKind::Text => {
            let text = table
                .get("text")
                .expect("a text node carries a text template")
                .as_str()
                .expect("text is a string");
            Node::new_text(name, Template::parse(text))
        }
    };
    let visible = match table.get("visible") {
        Some(value) => Binding::parse_toml(value),
        None => Binding::Literal(Value::Bool(true)),
    };
    let mut style = Style::default();
    apply_style(table, &mut style);
    node.with_style(style).with_visible(visible)
}

fn apply_style(table: &toml::map::Map<String, Toml>, style: &mut Style) {
    for (key, value) in table {
        match key.as_str() {
            "name" | "kind" | "text" | "visible" | "children" => {}
            "display" => {
                style.display = match parse_name(value) {
                    "flex" => Display::Flex,
                    "grid" => Display::Grid,
                    "block" => Display::Block,
                    "none" => Display::None,
                    other => panic!("unknown display {other:?}"),
                }
            }
            "direction" => {
                style.direction = match parse_name(value) {
                    "row" => Direction::Row,
                    "column" => Direction::Column,
                    other => panic!("unknown direction {other:?}"),
                }
            }
            "justify" => {
                style.justify = match parse_name(value) {
                    "start" => Justify::Start,
                    "center" => Justify::Center,
                    "end" => Justify::End,
                    "space_between" => Justify::SpaceBetween,
                    "space_around" => Justify::SpaceAround,
                    "space_evenly" => Justify::SpaceEvenly,
                    other => panic!("unknown justify {other:?}"),
                }
            }
            "align" => {
                style.align = match parse_name(value) {
                    "start" => Align::Start,
                    "center" => Align::Center,
                    "end" => Align::End,
                    "stretch" => Align::Stretch,
                    other => panic!("unknown align {other:?}"),
                }
            }
            "gap" => style.gap = parse_number(value),
            "width" => style.width = parse_dimension(value),
            "height" => style.height = parse_dimension(value),
            "min_width" => style.min_width = parse_dimension(value),
            "max_width" => style.max_width = parse_dimension(value),
            "min_height" => style.min_height = parse_dimension(value),
            "max_height" => style.max_height = parse_dimension(value),
            "padding" => style.padding = parse_edges(value),
            "margin" => style.margin = parse_edges(value),
            "border_width" => style.border_width = parse_edges(value),
            "border_color" => style.border_color = parse_color(value),
            "flex_grow" => style.flex_grow = parse_number(value),
            "flex_shrink" => style.flex_shrink = parse_number(value),
            "position" => {
                style.position = match parse_name(value) {
                    "relative" => Position::Relative,
                    "absolute" => Position::Absolute,
                    other => panic!("unknown position {other:?}"),
                }
            }
            "top" => style.inset.top = parse_dimension(value),
            "right" => style.inset.right = parse_dimension(value),
            "bottom" => style.inset.bottom = parse_dimension(value),
            "left" => style.inset.left = parse_dimension(value),
            "overflow" => {
                style.overflow = match parse_name(value) {
                    "visible" => Overflow::Visible,
                    "hidden" => Overflow::Hidden,
                    other => panic!("unknown overflow {other:?}"),
                }
            }
            "background" => style.background = parse_background(value),
            "radius" => style.radius = parse_corners(value),
            "color" => style.text.color = parse_color(value),
            "font_size" => style.text.size = parse_number(value),
            "line_height" => style.text.line_height = Some(parse_number(value)),
            "font_family" => {
                style.text.family =
                    Some(value.as_str().expect("font_family is a string").to_string())
            }
            "font_weight" => {
                style.text.weight = value
                    .as_integer()
                    .expect("font_weight is an integer")
                    .try_into()
                    .expect("font_weight fits in u16")
            }
            "text_align" => {
                style.text.align = match parse_name(value) {
                    "left" => TextAlign::Left,
                    "center" => TextAlign::Center,
                    "right" => TextAlign::Right,
                    other => panic!("unknown text_align {other:?}"),
                }
            }
            "wrap" => {
                style.text.wrap = match parse_name(value) {
                    "none" => TextWrap::None,
                    "word" => TextWrap::Word,
                    "glyph" => TextWrap::Glyph,
                    "word_or_glyph" => TextWrap::WordOrGlyph,
                    other => panic!("unknown wrap {other:?}"),
                }
            }
            "pointer" => {
                style.pointer = value.as_bool().expect("pointer is a bool");
            }
            other => panic!("unknown node property {other:?}"),
        }
    }
}

fn parse_name(value: &Toml) -> &str {
    value.as_str().expect("an enum value is a string")
}

fn parse_number(value: &Toml) -> f32 {
    match value {
        Toml::Integer(number) => *number as f32,
        Toml::Float(number) => *number as f32,
        other => panic!("expected a number, found {other:?}"),
    }
}

fn parse_dimension(value: &Toml) -> Dimension {
    match value {
        Toml::Integer(_) | Toml::Float(_) => Dimension::Length(parse_number(value)),
        Toml::String(text) => {
            if text == "auto" {
                Dimension::Auto
            } else if let Some(number) = text.strip_suffix('%') {
                Dimension::Percent(number.parse().expect("a percentage number"))
            } else if let Some(number) = text.strip_suffix("px") {
                Dimension::Length(number.parse().expect("a pixel number"))
            } else {
                panic!("unknown dimension {text:?}")
            }
        }
        other => panic!("expected a dimension, found {other:?}"),
    }
}

fn parse_edges(value: &Toml) -> Edges {
    match value {
        Toml::Integer(_) | Toml::Float(_) => Edges::all(parse_number(value)),
        Toml::Array(items) if items.len() == 2 => {
            let vertical = parse_number(&items[0]);
            let horizontal = parse_number(&items[1]);
            Edges::new(vertical, horizontal, vertical, horizontal)
        }
        Toml::Array(items) if items.len() == 4 => Edges::new(
            parse_number(&items[0]),
            parse_number(&items[1]),
            parse_number(&items[2]),
            parse_number(&items[3]),
        ),
        Toml::Table(table) => Edges::new(
            table.get("top").map_or(0.0, parse_number),
            table.get("right").map_or(0.0, parse_number),
            table.get("bottom").map_or(0.0, parse_number),
            table.get("left").map_or(0.0, parse_number),
        ),
        other => panic!("expected edges, found {other:?}"),
    }
}

fn parse_corners(value: &Toml) -> Corners {
    match value {
        Toml::Integer(_) | Toml::Float(_) => Corners::all(parse_number(value)),
        Toml::Array(items) if items.len() == 4 => Corners {
            top_left: parse_number(&items[0]),
            top_right: parse_number(&items[1]),
            bottom_right: parse_number(&items[2]),
            bottom_left: parse_number(&items[3]),
        },
        Toml::Table(table) => Corners {
            top_left: table.get("top_left").map_or(0.0, parse_number),
            top_right: table.get("top_right").map_or(0.0, parse_number),
            bottom_right: table.get("bottom_right").map_or(0.0, parse_number),
            bottom_left: table.get("bottom_left").map_or(0.0, parse_number),
        },
        other => panic!("expected corners, found {other:?}"),
    }
}

fn parse_color(value: &Toml) -> Color {
    let text = value.as_str().expect("a color is a hex string");
    Color::from_hex(text)
}

fn parse_background(value: &Toml) -> Background {
    match value {
        Toml::String(text) if text == "none" => Background::None,
        Toml::String(_) => Background::Solid(parse_color(value)),
        Toml::Table(table) => {
            let from = parse_color(table.get("from").expect("a gradient defines a from color"));
            let to = parse_color(table.get("to").expect("a gradient defines a to color"));
            let direction = match table.get("direction") {
                None => GradientDirection::Vertical,
                Some(direction) => match parse_name(direction) {
                    "horizontal" => GradientDirection::Horizontal,
                    "vertical" => GradientDirection::Vertical,
                    other => panic!("unknown gradient direction {other:?}"),
                },
            };
            Background::Gradient {
                from,
                to,
                direction,
            }
        }
        other => panic!("expected a background, found {other:?}"),
    }
}
