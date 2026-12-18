use crate::document::Document;
use crate::node::{Binding, Node, NodeKind};
use crate::style::{
    Align, Background, Dimension, Direction, Display, Easing, GradientDirection, Justify, Overflow,
    Position, Role, Spring, StateStyles, Style, StylePatch, TextAlign, TextWrap, Transition,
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
    "disabled",
    "focusable",
    "role",
    "label",
    "states",
    "transition",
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
    "scrollbar_color",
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
    let disabled = match table.get("disabled") {
        Some(value) => Binding::parse_toml(value),
        None => Binding::Literal(Value::Bool(false)),
    };
    let focusable = table
        .get("focusable")
        .map(|value| value.as_bool().expect("focusable is a bool"))
        .unwrap_or(false);
    let role = table.get("role").map(|value| parse_role(parse_name(value)));
    let label = table
        .get("label")
        .map(|value| Template::parse(value.as_str().expect("label is a string template")));
    let states = match table.get("states") {
        Some(value) => parse_states(value.as_table().expect("states is a table of state tables")),
        None => StateStyles::default(),
    };
    let transition = match table.get("transition") {
        Some(value) => parse_transition(value.as_table().expect("transition is a table")),
        None => Transition::Instant,
    };
    let mut style = Style::default();
    parse_node_style(table).apply(&mut style);
    node.with_style(style)
        .with_states(states)
        .with_transition(transition)
        .with_visible(visible)
        .with_disabled(disabled)
        .with_focusable(focusable)
        .with_role(role)
        .with_label(label)
}

fn parse_states(table: &toml::map::Map<String, Toml>) -> StateStyles {
    let mut states = StateStyles::default();
    for (key, value) in table {
        let patch = parse_state_patch(
            value
                .as_table()
                .unwrap_or_else(|| panic!("state {key:?} must be a table")),
        );
        match key.as_str() {
            "hover" => states.hover = Some(patch),
            "active" => states.active = Some(patch),
            "focus" => states.focus = Some(patch),
            "disabled" => states.disabled = Some(patch),
            other => panic!("unknown interaction state {other:?}"),
        }
    }
    states
}

fn parse_state_patch(table: &toml::map::Map<String, Toml>) -> StylePatch {
    let mut patch = StylePatch::default();
    for (key, value) in table {
        parse_style_property(&mut patch, key, value);
    }
    patch
}

fn parse_node_style(table: &toml::map::Map<String, Toml>) -> StylePatch {
    let mut patch = StylePatch::default();
    for (key, value) in table {
        match key.as_str() {
            "name" | "kind" | "text" | "visible" | "disabled" | "focusable" | "role" | "label"
            | "states" | "transition" | "children" => {}
            _ => parse_style_property(&mut patch, key, value),
        }
    }
    patch
}

fn parse_style_property(patch: &mut StylePatch, key: &str, value: &Toml) {
    match key {
        "display" => {
            patch.display = Some(match parse_name(value) {
                "flex" => Display::Flex,
                "grid" => Display::Grid,
                "block" => Display::Block,
                "none" => Display::None,
                other => panic!("unknown display {other:?}"),
            })
        }
        "direction" => {
            patch.direction = Some(match parse_name(value) {
                "row" => Direction::Row,
                "column" => Direction::Column,
                other => panic!("unknown direction {other:?}"),
            })
        }
        "justify" => {
            patch.justify = Some(match parse_name(value) {
                "start" => Justify::Start,
                "center" => Justify::Center,
                "end" => Justify::End,
                "space_between" => Justify::SpaceBetween,
                "space_around" => Justify::SpaceAround,
                "space_evenly" => Justify::SpaceEvenly,
                other => panic!("unknown justify {other:?}"),
            })
        }
        "align" => {
            patch.align = Some(match parse_name(value) {
                "start" => Align::Start,
                "center" => Align::Center,
                "end" => Align::End,
                "stretch" => Align::Stretch,
                other => panic!("unknown align {other:?}"),
            })
        }
        "gap" => patch.gap = Some(parse_number(value)),
        "width" => patch.width = Some(parse_dimension(value)),
        "height" => patch.height = Some(parse_dimension(value)),
        "min_width" => patch.min_width = Some(parse_dimension(value)),
        "max_width" => patch.max_width = Some(parse_dimension(value)),
        "min_height" => patch.min_height = Some(parse_dimension(value)),
        "max_height" => patch.max_height = Some(parse_dimension(value)),
        "padding" => patch.padding = Some(parse_edges(value)),
        "margin" => patch.margin = Some(parse_edges(value)),
        "border_width" => patch.border_width = Some(parse_edges(value)),
        "border_color" => patch.border_color = Some(parse_color(value)),
        "scrollbar_color" => patch.scrollbar_color = Some(parse_color(value)),
        "flex_grow" => patch.flex_grow = Some(parse_number(value)),
        "flex_shrink" => patch.flex_shrink = Some(parse_number(value)),
        "position" => {
            patch.position = Some(match parse_name(value) {
                "relative" => Position::Relative,
                "absolute" => Position::Absolute,
                other => panic!("unknown position {other:?}"),
            })
        }
        "top" => patch.inset_top = Some(parse_dimension(value)),
        "right" => patch.inset_right = Some(parse_dimension(value)),
        "bottom" => patch.inset_bottom = Some(parse_dimension(value)),
        "left" => patch.inset_left = Some(parse_dimension(value)),
        "overflow" => {
            patch.overflow = Some(match parse_name(value) {
                "visible" => Overflow::Visible,
                "hidden" => Overflow::Hidden,
                "scroll" => Overflow::Scroll,
                other => panic!("unknown overflow {other:?}"),
            })
        }
        "background" => patch.background = Some(parse_background(value)),
        "radius" => patch.radius = Some(parse_corners(value)),
        "color" => patch.text_color = Some(parse_color(value)),
        "font_size" => patch.font_size = Some(parse_number(value)),
        "line_height" => patch.line_height = Some(parse_number(value)),
        "font_family" => {
            patch.font_family = Some(value.as_str().expect("font_family is a string").to_string())
        }
        "font_weight" => {
            patch.font_weight = Some(
                value
                    .as_integer()
                    .expect("font_weight is an integer")
                    .try_into()
                    .expect("font_weight fits in u16"),
            )
        }
        "text_align" => {
            patch.text_align = Some(match parse_name(value) {
                "left" => TextAlign::Left,
                "center" => TextAlign::Center,
                "right" => TextAlign::Right,
                other => panic!("unknown text_align {other:?}"),
            })
        }
        "wrap" => {
            patch.wrap = Some(match parse_name(value) {
                "none" => TextWrap::None,
                "word" => TextWrap::Word,
                "glyph" => TextWrap::Glyph,
                "word_or_glyph" => TextWrap::WordOrGlyph,
                other => panic!("unknown wrap {other:?}"),
            })
        }
        "pointer" => {
            patch.pointer = Some(value.as_bool().expect("pointer is a bool"));
        }
        other => panic!("unknown style property {other:?}"),
    }
}

fn parse_role(name: &str) -> Role {
    match name {
        "generic" => Role::Generic,
        "button" => Role::Button,
        "label" => Role::Label,
        "paragraph" => Role::Paragraph,
        "image" => Role::Image,
        "link" => Role::Link,
        "text_input" => Role::TextInput,
        "list" => Role::List,
        "list_item" => Role::ListItem,
        "checkbox" => Role::Checkbox,
        other => panic!("unknown role {other:?}"),
    }
}

fn parse_transition(table: &toml::map::Map<String, Toml>) -> Transition {
    for key in table.keys() {
        assert!(
            matches!(
                key.as_str(),
                "duration_ms" | "easing" | "stiffness" | "damping" | "mass"
            ),
            "unknown transition property {key:?}"
        );
    }
    let is_spring = table.contains_key("stiffness") || table.contains_key("damping");
    if is_spring {
        let stiffness = parse_number(
            table
                .get("stiffness")
                .expect("a spring transition defines stiffness"),
        );
        let damping = parse_number(
            table
                .get("damping")
                .expect("a spring transition defines damping"),
        );
        let mass = table.get("mass").map_or(1.0, parse_number);
        assert!(
            stiffness > 0.0 && damping >= 0.0 && mass > 0.0,
            "spring parameters are positive"
        );
        Transition::Spring(Spring {
            stiffness,
            damping,
            mass,
        })
    } else {
        let duration_ms = parse_number(
            table
                .get("duration_ms")
                .expect("a tween transition defines duration_ms"),
        );
        assert!(duration_ms >= 0.0, "transition duration is non-negative");
        let easing = match table.get("easing") {
            Some(value) => match parse_name(value) {
                "linear" => Easing::Linear,
                "ease_in" => Easing::EaseIn,
                "ease_out" => Easing::EaseOut,
                "ease_in_out" => Easing::EaseInOut,
                other => panic!("unknown easing {other:?}"),
            },
            None => Easing::Linear,
        };
        Transition::Tween {
            duration_ms,
            easing,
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
