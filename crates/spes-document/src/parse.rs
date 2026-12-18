use crate::action::{Action, parse_action};
use crate::document::Document;
use crate::node::{Binding, Node, NodeId, NodeKind, NodeTemplate};
use crate::style::{
    Align, Background, BlendMode, BoxShadow, Dimension, Direction, Display, Easing, Gradient,
    GradientDirection, GradientStop, ImageBackground, ImageFit, Justify, Overflow, Position, Role,
    Spring, StateStyles, Style, StylePatch, TextAlign, TextWrap, Transition,
};
use spes_color::Color;
use spes_data::{Path, Template, Value};
use spes_geometry::{Corners, Edges};
use spes_input::KeyChord;
use std::collections::{BTreeMap, HashMap};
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
    for key in root.keys() {
        assert!(
            matches!(key.as_str(), "data" | "ui" | "actions" | "keymap"),
            "unknown document section {key:?}"
        );
    }
    let data = match root.get("data") {
        Some(value) => Value::from_toml(value.clone()),
        None => Value::Table(BTreeMap::new()),
    };
    let ui = root
        .get("ui")
        .expect("the document defines a [ui] table")
        .as_table()
        .expect("the [ui] entry is a table");
    let actions = match root.get("actions") {
        Some(Toml::Table(table)) => table
            .iter()
            .map(|(name, value)| {
                let action = parse_action(
                    value
                        .as_table()
                        .unwrap_or_else(|| panic!("action {name:?} is a table")),
                );
                (name.clone(), action)
            })
            .collect(),
        Some(other) => panic!("actions must be a table, found {other:?}"),
        None => HashMap::new(),
    };
    let keymap = match root.get("keymap") {
        Some(Toml::Table(table)) => table
            .iter()
            .map(|(chord, value)| {
                let action = value
                    .as_str()
                    .unwrap_or_else(|| panic!("keymap entry {chord:?} names an action"))
                    .to_string();
                (KeyChord::parse(chord), action)
            })
            .collect(),
        Some(other) => panic!("keymap must be a table, found {other:?}"),
        None => HashMap::new(),
    };
    let document = build_document(ui, actions, keymap);
    DocumentFile { document, data }
}

fn build_document(
    ui: &toml::map::Map<String, Toml>,
    actions: HashMap<String, Action>,
    keymap: HashMap<KeyChord, String>,
) -> Document {
    let tree = parse_tree(ui);
    let mut document = Document::new(tree.node);
    let root = document.root();
    for child in tree.children {
        insert_child(&mut document, root, child);
    }
    document.set_interactions(actions, keymap);
    document.validate_interactions();
    document
}

struct ParsedNode {
    node: Node,
    children: Vec<ParsedNode>,
}

fn parse_tree(table: &toml::map::Map<String, Toml>) -> ParsedNode {
    let node = parse_node(table);
    let mut children = parse_children(table);
    let node = if let Some(value) = table.get("for_each") {
        let source = Path::parse(value.as_str().expect("for_each is a data path"));
        let extent = parse_number(
            table
                .get("item_extent")
                .expect("a for_each list defines item_extent"),
        );
        assert_eq!(
            children.len(),
            1,
            "a for_each node declares exactly one item template child"
        );
        let child = children.pop().expect("the list template child exists");
        let template = into_template(child);
        assert!(
            !template_contains_list(&template),
            "a list template cannot nest another list"
        );
        let node = node.with_list(source, extent, template);
        let style = node.style();
        assert_eq!(
            style.overflow,
            Overflow::Scroll,
            "a for_each list is a scroll container"
        );
        assert_eq!(
            style.display,
            Display::Flex,
            "a for_each list uses flex layout"
        );
        assert_eq!(
            style.justify,
            Justify::Start,
            "a for_each list starts its content at the origin"
        );
        assert_eq!(
            style.align,
            Align::Stretch,
            "a for_each list stretches items across its cross axis"
        );
        assert_eq!(
            style.gap, 0.0,
            "a for_each list has no gap between children"
        );
        node
    } else {
        assert!(
            !table.contains_key("item_extent"),
            "item_extent requires for_each"
        );
        node
    };
    ParsedNode { node, children }
}

fn into_template(parsed: ParsedNode) -> NodeTemplate {
    NodeTemplate {
        node: parsed.node,
        children: parsed.children.into_iter().map(into_template).collect(),
    }
}

fn template_contains_list(template: &NodeTemplate) -> bool {
    template.node.list_source().is_some() || template.children.iter().any(template_contains_list)
}

fn insert_child(document: &mut Document, parent: NodeId, parsed: ParsedNode) {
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
                parse_tree(child)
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
    "box_shadow",
    "radius",
    "opacity",
    "blur",
    "backdrop_blur",
    "blend_mode",
    "color",
    "font_size",
    "line_height",
    "font_family",
    "font_weight",
    "text_align",
    "wrap",
    "pointer",
    "for_each",
    "item_extent",
    "on_click",
    "keys",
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
    let on_click = table.get("on_click").map(|value| {
        value
            .as_str()
            .expect("on_click is an action name")
            .to_string()
    });
    let keymap = match table.get("keys") {
        Some(value) => parse_keymap(value.as_table().expect("keys is a table of chords")),
        None => HashMap::new(),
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
        .with_on_click(on_click)
        .with_keymap(keymap)
}

fn parse_keymap(table: &toml::map::Map<String, Toml>) -> HashMap<KeyChord, String> {
    table
        .iter()
        .map(|(chord, value)| {
            let action = value
                .as_str()
                .unwrap_or_else(|| panic!("key binding {chord:?} names an action"))
                .to_string();
            (KeyChord::parse(chord), action)
        })
        .collect()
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
            | "states" | "transition" | "children" | "for_each" | "item_extent" | "on_click"
            | "keys" => {}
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
        "box_shadow" => patch.shadows = Some(parse_box_shadows(value)),
        "radius" => patch.radius = Some(parse_corners(value)),
        "opacity" => {
            let opacity = parse_number(value);
            assert!(
                opacity.is_finite() && (0.0..=1.0).contains(&opacity),
                "opacity lies between zero and one"
            );
            patch.opacity = Some(opacity);
        }
        "blur" => {
            let blur = parse_number(value);
            assert!(
                blur.is_finite() && blur >= 0.0,
                "blur radius is non-negative and finite"
            );
            patch.blur = Some(blur);
        }
        "backdrop_blur" => {
            let blur = parse_number(value);
            assert!(
                blur.is_finite() && blur >= 0.0,
                "backdrop blur radius is non-negative and finite"
            );
            patch.backdrop_blur = Some(blur);
        }
        "blend_mode" => {
            patch.blend_mode = Some(match parse_name(value) {
                "normal" => BlendMode::Normal,
                "multiply" => BlendMode::Multiply,
                "screen" => BlendMode::Screen,
                "overlay" => BlendMode::Overlay,
                "darken" => BlendMode::Darken,
                "lighten" => BlendMode::Lighten,
                "color_dodge" => BlendMode::ColorDodge,
                "color_burn" => BlendMode::ColorBurn,
                "hard_light" => BlendMode::HardLight,
                "soft_light" => BlendMode::SoftLight,
                "difference" => BlendMode::Difference,
                "exclusion" => BlendMode::Exclusion,
                "hue" => BlendMode::Hue,
                "saturation" => BlendMode::Saturation,
                "color" => BlendMode::Color,
                "luminosity" => BlendMode::Luminosity,
                other => panic!("unknown blend mode {other:?}"),
            })
        }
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
            if table.contains_key("image") || table.contains_key("source") {
                parse_image_background(table)
            } else {
                parse_gradient_background(table)
            }
        }
        other => panic!("expected a background, found {other:?}"),
    }
}

fn parse_image_background(table: &toml::map::Map<String, Toml>) -> Background {
    for key in table.keys() {
        assert!(
            matches!(key.as_str(), "image" | "source" | "fit" | "slice"),
            "unknown image background property {key:?}"
        );
    }
    let source = match (table.get("image"), table.get("source")) {
        (Some(value), None) | (None, Some(value)) => value
            .as_str()
            .expect("an image background names a registered image")
            .to_string(),
        _ => panic!("an image background declares exactly one image source"),
    };
    assert!(
        !source.is_empty(),
        "an image background source is not empty"
    );
    let fit = match table.get("fit") {
        None => ImageFit::Fill,
        Some(value) => match parse_name(value) {
            "fill" => ImageFit::Fill,
            "contain" => ImageFit::Contain,
            "cover" => ImageFit::Cover,
            other => panic!("unknown image fit {other:?}"),
        },
    };
    let slice = match table.get("slice") {
        Some(value) => parse_edges(value),
        None => Edges::ZERO,
    };
    assert!(
        slice.top >= 0.0 && slice.right >= 0.0 && slice.bottom >= 0.0 && slice.left >= 0.0,
        "nine-slice insets are non-negative"
    );
    Background::Image(ImageBackground { source, fit, slice })
}

fn parse_gradient_background(table: &toml::map::Map<String, Toml>) -> Background {
    for key in table.keys() {
        assert!(
            matches!(
                key.as_str(),
                "stops" | "from" | "to" | "direction" | "angle"
            ),
            "unknown gradient property {key:?}"
        );
    }
    let stops = match table.get("stops") {
        Some(value) => {
            assert!(
                !table.contains_key("from") && !table.contains_key("to"),
                "a gradient declares stops or from/to colors, not both"
            );
            let items = value
                .as_array()
                .expect("gradient stops are an array of tables");
            assert!(!items.is_empty(), "a gradient declares at least one stop");
            let stops: Vec<GradientStop> = items
                .iter()
                .map(|item| {
                    let stop = item.as_table().expect("a gradient stop is a table");
                    for key in stop.keys() {
                        assert!(
                            matches!(key.as_str(), "position" | "color"),
                            "unknown gradient stop property {key:?}"
                        );
                    }
                    let position = parse_number(
                        stop.get("position")
                            .expect("a gradient stop defines position"),
                    );
                    assert!(
                        (0.0..=1.0).contains(&position),
                        "a gradient stop position lies between zero and one"
                    );
                    let color =
                        parse_color(stop.get("color").expect("a gradient stop defines color"));
                    GradientStop { position, color }
                })
                .collect();
            for pair in stops.windows(2) {
                assert!(
                    pair[0].position <= pair[1].position,
                    "gradient stop positions are non-decreasing"
                );
            }
            stops
        }
        None => {
            let from = parse_color(table.get("from").expect("a gradient defines a from color"));
            let to = parse_color(table.get("to").expect("a gradient defines a to color"));
            assert!(
                !table.contains_key("angle"),
                "a from/to gradient uses direction rather than angle"
            );
            vec![
                GradientStop {
                    position: 0.0,
                    color: from,
                },
                GradientStop {
                    position: 1.0,
                    color: to,
                },
            ]
        }
    };
    let direction = match (table.get("direction"), table.get("angle")) {
        (Some(_), Some(_)) => panic!("a gradient declares direction or angle, not both"),
        (Some(direction), None) => match parse_name(direction) {
            "horizontal" => GradientDirection::Horizontal,
            "vertical" => GradientDirection::Vertical,
            other => panic!("unknown gradient direction {other:?}"),
        },
        (None, Some(angle)) => {
            let degrees = parse_number(angle);
            assert!(degrees.is_finite(), "a gradient angle is finite");
            GradientDirection::Angle(degrees)
        }
        (None, None) => GradientDirection::Vertical,
    };
    Background::Gradient(Gradient { stops, direction })
}

fn parse_box_shadows(value: &Toml) -> Vec<BoxShadow> {
    let parse_one = |table: &toml::map::Map<String, Toml>| {
        for key in table.keys() {
            assert!(
                matches!(
                    key.as_str(),
                    "x" | "y" | "offset_x" | "offset_y" | "blur" | "spread" | "color"
                ),
                "unknown box shadow property {key:?}"
            );
        }
        assert!(
            !(table.contains_key("x") && table.contains_key("offset_x")),
            "a box shadow declares x or offset_x, not both"
        );
        assert!(
            !(table.contains_key("y") && table.contains_key("offset_y")),
            "a box shadow declares y or offset_y, not both"
        );
        let x = table
            .get("x")
            .or_else(|| table.get("offset_x"))
            .map_or(0.0, parse_number);
        let y = table
            .get("y")
            .or_else(|| table.get("offset_y"))
            .map_or(0.0, parse_number);
        let blur = table.get("blur").map_or(0.0, parse_number);
        let spread = table.get("spread").map_or(0.0, parse_number);
        assert!(
            blur >= 0.0 && blur.is_finite(),
            "shadow blur is non-negative"
        );
        assert!(spread.is_finite(), "shadow spread is finite");
        let color = parse_color(table.get("color").expect("a box shadow defines a color"));
        BoxShadow {
            x,
            y,
            blur,
            spread,
            color,
        }
    };
    match value {
        Toml::Table(table) => vec![parse_one(table)],
        Toml::Array(items) => items
            .iter()
            .map(|item| parse_one(item.as_table().expect("a box shadow entry is a table")))
            .collect(),
        other => panic!("expected a box shadow table or array, found {other:?}"),
    }
}
