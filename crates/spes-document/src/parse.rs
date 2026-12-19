use crate::action::{Action, parse_action};
use crate::animation::{
    Animation, AnimationDirection, AnimationFill, AnimationGroup, AnimationIterations,
    AnimationTimeline, Keyframe, KeyframeTrack, TimelineAxis, TimelineRange,
};
use crate::document::Document;
use crate::machine::Machine;
use crate::menu::parse_menu;
use crate::node::{
    Binding, Node, NodeEvent, NodeId, NodeKind, NodeRelations, NodeTemplate, TableColumn,
    TableSpec, TableSpecBuilder, TableTemplates, TextSpan, TreeSpec,
};
use crate::popover::{PopoverPlacement, PopoverSpec};
use crate::query::ContainerQuery;
use crate::style::{
    Align, AlignContent, AlignSelf, AnchorFunction, AnchorLength, AnchorScope, AnchorSide,
    AnchorSize, AnchorSizeFunction, Background, BackgroundLayer, BlendMode, BorderColors,
    BorderStyle, BorderStyles, BoxShadow, BoxSizing, Clear, CursorStyle, Dimension, Direction,
    Display, Easing, FieldSizing, FilterMatrix, FlexWrap, Float, FontFeature, FontStretch,
    FontStyle, FontVariation, Gradient, GradientDirection, GradientKind, GradientStop,
    GridAutoFlow, GridAxisPlacement, GridPlacement, GridRepeat, GridTemplateArea,
    GridTemplateAreas, GridTrack, GridTrackBreadth, ImageBackground, ImageFit, Justify, LineBreak,
    LiveRegion, MaskMode, Overflow, OverflowWrap, OverscrollBehavior, PointerEvents, Position,
    PositionArea, PositionAreaAxis, PositionTryFallback, PositionTryOrder, PositionTryTactic, Role,
    STYLE_PROPERTIES, ScrollSnapAlign, ScrollSnapAxis, ScrollSnapStrictness, ScrollSnapType,
    SnapAlign, Spring, StateStyles, StepPosition, Style, StyleBinding, StyleLayer, StylePatch,
    TextAlign, TextDecoration, TextDirection, TextIndent, TextOverflow, TextStylePatch,
    TextTransform, TextWrap, Transition, TryTactic, UnderlineStyle, VariableBinding,
    ViewTransitionSpec, Visibility, VisualStylePatch, WordBreak, is_style_property,
    is_text_style_property,
};
use crate::theme::{ColorScheme, ThemeSet};
use crate::timer::TimerSpec;
use crate::validation::Validation;
use crate::window::{WindowAction, WindowSpec};
use spes_color::Color;
use spes_data::{Computed, Expression, Path, Scope, ScopeBinding, Store, Template, Value};
use spes_geometry::{
    ClipPath, CornerShape, CornerShapes, Corners, Edges, LengthPercentage, PathData,
};
use spes_input::KeyChord;
use spes_locale::{Catalog, Locale};
use std::collections::{BTreeMap, HashMap};
use std::num::NonZeroU32;
use toml::Value as Toml;

type Table = toml::map::Map<String, Toml>;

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
            matches!(
                key.as_str(),
                "data"
                    | "theme"
                    | "themes"
                    | "ui"
                    | "actions"
                    | "keymap"
                    | "components"
                    | "machines"
                    | "animations"
                    | "queries"
                    | "menus"
                    | "app_menu"
                    | "window"
                    | "i18n"
                    | "computed"
                    | "timers"
                    | "view_transition"
            ),
            "unknown document section {key:?}"
        );
    }
    let catalog = match root.get("i18n") {
        Some(Toml::Table(table)) => parse_i18n(table),
        Some(other) => panic!("i18n must be a table, found {other:?}"),
        None => Catalog::default(),
    };
    let mut data_value = match root.get("data") {
        Some(value) => Value::from_toml(value.clone()),
        None => Value::Table(BTreeMap::new()),
    };
    let Value::Table(data_table) = &mut data_value else {
        panic!("the document data is a table");
    };
    let base_theme = match root.get("theme") {
        Some(theme) => value_table(theme.as_table().expect("the document theme is a table")),
        None => BTreeMap::new(),
    };
    let mut light_theme = None;
    let mut dark_theme = None;
    let mut high_contrast_theme = None;
    let mut light_high_contrast_theme = None;
    let mut dark_high_contrast_theme = None;
    if let Some(themes) = root.get("themes") {
        let table = themes.as_table().expect("the document themes is a table");
        for (name, value) in table {
            let tokens = value_table(
                value
                    .as_table()
                    .unwrap_or_else(|| panic!("the {name:?} theme is a table")),
            );
            match name.as_str() {
                "light" => light_theme = Some(tokens),
                "dark" => dark_theme = Some(tokens),
                "high_contrast" => high_contrast_theme = Some(tokens),
                "light_high_contrast" => light_high_contrast_theme = Some(tokens),
                "dark_high_contrast" => dark_high_contrast_theme = Some(tokens),
                other => panic!("unknown theme variant {other:?}"),
            }
        }
    }
    let theme = ThemeSet::new(base_theme, light_theme, dark_theme).with_high_contrast(
        high_contrast_theme,
        light_high_contrast_theme,
        dark_high_contrast_theme,
    );
    if !theme.is_empty() {
        assert!(
            !data_table.contains_key("theme"),
            "the document data does not also define the theme section"
        );
        data_table.insert("theme".to_string(), theme.resolve(ColorScheme::Light));
    }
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
    let mut machines = HashMap::new();
    if let Some(machines_value) = root.get("machines") {
        let machine_table = machines_value
            .as_table()
            .expect("the machines section is a table");
        assert!(
            !data_table.contains_key("machines"),
            "the document data does not also define the machines section"
        );
        let mut state_root = BTreeMap::new();
        for (name, definition) in machine_table {
            let parsed = Value::from_toml(definition.clone());
            let machine = Machine::parse(name, &parsed);
            let mut state = BTreeMap::new();
            state.insert(
                "state".to_string(),
                Value::Text(machine.initial().to_string()),
            );
            for candidate in machine.states() {
                state.insert(
                    candidate.to_string(),
                    Value::Bool(candidate == machine.initial()),
                );
            }
            state_root.insert(name.clone(), Value::Table(state));
            machines.insert(name.clone(), machine);
        }
        data_table.insert("machines".to_string(), Value::Table(state_root));
    }
    let animations = match root.get("animations") {
        Some(Toml::Table(table)) => parse_animations(table),
        Some(other) => panic!("animations must be a table, found {other:?}"),
        None => HashMap::new(),
    };
    let queries = match root.get("queries") {
        Some(Toml::Table(table)) => table
            .iter()
            .map(|(name, value)| {
                assert!(!name.is_empty(), "a query name is non-empty");
                let table = value
                    .as_table()
                    .unwrap_or_else(|| panic!("query {name:?} is a table"));
                (name.clone(), ContainerQuery::parse(table))
            })
            .collect(),
        Some(other) => panic!("queries must be a table, found {other:?}"),
        None => BTreeMap::new(),
    };
    let menus = match root.get("menus") {
        Some(Toml::Table(table)) => table
            .iter()
            .map(|(name, value)| {
                let definition = value
                    .as_table()
                    .unwrap_or_else(|| panic!("menu {name:?} is a table"));
                (name.clone(), parse_menu(definition))
            })
            .collect(),
        Some(other) => panic!("menus must be a table, found {other:?}"),
        None => HashMap::new(),
    };
    let app_menu = root
        .get("app_menu")
        .map(|value| value.as_str().expect("app_menu names a menu").to_string());
    let window = match root.get("window") {
        Some(value) => parse_window_spec(value.as_table().expect("the window section is a table")),
        None => WindowSpec::default(),
    };
    let computed = match root.get("computed") {
        Some(Toml::Table(table)) => parse_computed(table),
        Some(other) => panic!("computed must be a table, found {other:?}"),
        None => Vec::new(),
    };
    let timers = match root.get("timers") {
        Some(Toml::Table(table)) => table
            .iter()
            .map(|(name, value)| {
                assert!(!name.is_empty(), "a timer name is non-empty");
                let definition = value
                    .as_table()
                    .unwrap_or_else(|| panic!("timer {name:?} is a table"));
                (name.clone(), TimerSpec::parse(name, definition))
            })
            .collect(),
        Some(other) => panic!("timers must be a table, found {other:?}"),
        None => BTreeMap::new(),
    };
    let view_transition = match root.get("view_transition") {
        Some(value) => parse_view_transition(
            value
                .as_table()
                .expect("the view_transition section is a table"),
        ),
        None => ViewTransitionSpec::default(),
    };
    let components = match root.get("components") {
        Some(Toml::Table(table)) => table
            .iter()
            .map(|(name, value)| {
                (
                    name.clone(),
                    value
                        .as_table()
                        .unwrap_or_else(|| panic!("component {name:?} is a table"))
                        .clone(),
                )
            })
            .collect(),
        Some(other) => panic!("components must be a table, found {other:?}"),
        None => HashMap::new(),
    };
    let ui = root
        .get("ui")
        .expect("the document defines a [ui] table")
        .as_table()
        .expect("the [ui] entry is a table");
    let document = build_document(
        ui,
        DocumentSections {
            components,
            actions,
            keymap,
            machines,
            animations,
            queries,
            theme,
            menus,
            app_menu,
            window,
            catalog,
            computed,
            timers,
            view_transition,
        },
    );
    DocumentFile {
        document,
        data: data_value,
    }
}

fn value_table(table: &Table) -> BTreeMap<String, Value> {
    table
        .iter()
        .map(|(key, value)| (key.clone(), Value::from_toml(value.clone())))
        .collect()
}

fn parse_computed(table: &Table) -> Vec<Computed> {
    let mut computed = Vec::new();
    collect_computed("", table, &mut computed);
    computed
}

fn collect_computed(prefix: &str, table: &Table, computed: &mut Vec<Computed>) {
    for (key, value) in table {
        assert!(!key.is_empty(), "a computed value name is non-empty");
        let path = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        if let Toml::Table(inner) = value {
            assert!(
                !inner.is_empty(),
                "the computed table {path:?} is not empty"
            );
            collect_computed(&path, inner, computed);
            continue;
        }
        let expression = match value {
            Toml::String(text) => match text.trim_start().strip_prefix('=') {
                Some(source) => Expression::parse(source),
                None => Expression::literal(Value::Text(text.clone())),
            },
            other => Expression::literal(Value::from_toml(other.clone())),
        };
        computed.push(Computed::new(Path::parse(&path), expression));
    }
}

fn parse_window_spec(table: &Table) -> WindowSpec {
    for key in table.keys() {
        assert!(
            matches!(
                key.as_str(),
                "title"
                    | "icon"
                    | "min_width"
                    | "min_height"
                    | "max_width"
                    | "max_height"
                    | "resizable"
                    | "always_on_top"
                    | "on_close"
            ),
            "unknown window property {key:?}"
        );
    }
    let mut spec = WindowSpec::default();
    if let Some(title) = table.get("title") {
        spec = spec.with_title(Template::parse(
            title.as_str().expect("window title is a string template"),
        ));
    }
    if let Some(icon) = table.get("icon") {
        spec = spec.with_icon(
            icon.as_str()
                .expect("window icon is an image resource name"),
        );
    }
    let dimension = |key: &str| -> Option<f32> {
        table.get(key).map(|value| match value {
            Toml::Integer(value) => *value as f32,
            Toml::Float(value) => *value as f32,
            other => panic!("window {key} is a number, found {other:?}"),
        })
    };
    match (dimension("min_width"), dimension("min_height")) {
        (Some(width), Some(height)) => spec = spec.with_min_size(width, height),
        (None, None) => {}
        _ => panic!("window minimum size declares both min_width and min_height"),
    }
    match (dimension("max_width"), dimension("max_height")) {
        (Some(width), Some(height)) => spec = spec.with_max_size(width, height),
        (None, None) => {}
        _ => panic!("window maximum size declares both max_width and max_height"),
    }
    if let Some(resizable) = table.get("resizable") {
        spec = spec.with_resizable(resizable.as_bool().expect("window resizable is a bool"));
    }
    if let Some(always_on_top) = table.get("always_on_top") {
        spec = spec.with_always_on_top(
            always_on_top
                .as_bool()
                .expect("window always_on_top is a bool"),
        );
    }
    if let Some(on_close) = table.get("on_close") {
        spec = spec.with_close_action(
            on_close
                .as_str()
                .expect("window on_close is an action name"),
        );
    }
    spec
}

struct DocumentSections {
    components: HashMap<String, Table>,
    actions: HashMap<String, Action>,
    keymap: HashMap<KeyChord, String>,
    machines: HashMap<String, Machine>,
    animations: HashMap<String, Animation>,
    queries: BTreeMap<String, ContainerQuery>,
    theme: ThemeSet,
    menus: HashMap<String, crate::menu::Menu>,
    app_menu: Option<String>,
    window: WindowSpec,
    catalog: Catalog,
    computed: Vec<Computed>,
    timers: BTreeMap<String, TimerSpec>,
    view_transition: ViewTransitionSpec,
}

fn parse_i18n(table: &Table) -> Catalog {
    for key in table.keys() {
        assert!(
            matches!(key.as_str(), "default" | "messages"),
            "unknown i18n property {key:?}"
        );
    }
    let mut catalog = match table.get("default") {
        Some(value) => Catalog::new(Locale::parse(
            value.as_str().expect("the i18n default locale is a string"),
        )),
        None => Catalog::default(),
    };
    if let Some(messages) = table.get("messages") {
        let locales = messages
            .as_table()
            .expect("the i18n messages section maps locales to tables");
        for (locale, entries) in locales {
            let locale = Locale::parse(locale);
            let entries = entries
                .as_table()
                .unwrap_or_else(|| panic!("the {locale} message catalog is a table"));
            for (key, pattern) in entries {
                catalog.insert_message(
                    locale.clone(),
                    key.clone(),
                    pattern
                        .as_str()
                        .unwrap_or_else(|| panic!("the message {locale}.{key} is a string"))
                        .to_string(),
                );
            }
        }
    }
    catalog
}

fn build_document(ui: &Table, sections: DocumentSections) -> Document {
    let DocumentSections {
        components,
        actions,
        keymap,
        machines,
        animations,
        queries,
        theme,
        menus,
        app_menu,
        window,
        catalog,
        computed,
        timers,
        view_transition,
    } = sections;
    let expander = Expander {
        components: &components,
    };
    let mut stack = Vec::new();
    let tree = expander.node(ui, None, None, &Naming::Keep, false, &mut stack);
    let mut document = Document::new(tree.node);
    let root = document.root();
    for child in tree.children {
        insert_child(&mut document, root, child);
    }
    document.set_interactions(actions, keymap);
    document.set_machines(machines);
    document.set_animations(animations);
    document.set_queries(queries);
    document.set_theme(theme);
    document.set_menus(menus);
    document.set_app_menu(app_menu);
    document.set_window(window);
    document.set_catalog(catalog);
    document.set_computed(computed);
    document.set_timers(timers);
    document.set_view_transition(view_transition);
    document.validate_interactions();
    document
}

#[derive(Clone)]
struct ParsedNode {
    node: Node,
    children: Vec<ParsedNode>,
}

struct ListBase {
    node: Node,
    children: Vec<ParsedNode>,
    source: Path,
    extent: Option<f32>,
    key: Option<String>,
}

#[derive(Clone)]
enum Naming {
    Keep,
    Rename { prefix: Option<String> },
}

struct Expander<'a> {
    components: &'a HashMap<String, Table>,
}

impl Expander<'_> {
    fn node(
        &self,
        table: &Table,
        scope: Option<&Scope>,
        slots: Option<&HashMap<String, Vec<ParsedNode>>>,
        naming: &Naming,
        root: bool,
        stack: &mut Vec<String>,
    ) -> ParsedNode {
        if table.contains_key("component") {
            return self.component_usage(table, scope, slots, naming, stack);
        }
        assert!(
            !table.contains_key("slot"),
            "a slot placeholder appears only among component children"
        );
        let name = node_name(table, naming, root);
        let node = parse_node(table, scope, name);
        let children = self.children(table, scope, slots, naming, stack);
        if let Some(value) = table.get("for_each") {
            let source = Path::parse(value.as_str().expect("for_each is a data path"));
            let extent = table.get("item_extent").map(|value| {
                let extent = parse_number(&Value::from_toml(value.clone()));
                assert!(
                    extent > 0.0 && extent.is_finite(),
                    "item_extent is a positive finite number"
                );
                extent
            });
            let key = table.get("item_key").map(|value| {
                value
                    .as_str()
                    .expect("item_key is a string field name")
                    .to_string()
            });
            if table.contains_key("tree") || table.contains_key("table") {
                let base = ListBase {
                    node,
                    children,
                    source,
                    extent,
                    key,
                };
                return if table.contains_key("tree") {
                    self.tree_for_each(table, base, scope, slots, stack)
                } else {
                    self.table_for_each(table, base, scope, slots, stack)
                };
            }
            let columns = table.get("columns").map(|value| {
                let columns = value
                    .as_integer()
                    .expect("a list column count is an integer");
                assert!(
                    columns > 0 && columns <= i64::from(u16::MAX),
                    "a list column count is positive"
                );
                usize::try_from(columns).expect("a list column count fits in usize")
            });
            assert_eq!(
                children.len(),
                1,
                "a for_each node declares exactly one item template child"
            );
            let child = children
                .into_iter()
                .next()
                .expect("the list template child exists");
            let template = into_template(child);
            let node = node.with_list(source, extent, columns, key, template);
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
            ParsedNode {
                node,
                children: vec![],
            }
        } else {
            assert!(
                !table.contains_key("item_extent"),
                "item_extent requires for_each"
            );
            assert!(!table.contains_key("table"), "table requires for_each");
            assert!(!table.contains_key("tree"), "tree requires for_each");
            assert!(
                !table.contains_key("table_header")
                    && !table.contains_key("table_row")
                    && !table.contains_key("table_cell")
                    && !table.contains_key("table_filter"),
                "table templates require a table"
            );
            assert!(!table.contains_key("columns"), "columns requires for_each");
            assert!(
                !table.contains_key("item_key"),
                "item_key requires for_each"
            );
            ParsedNode { node, children }
        }
    }

    fn tree_for_each(
        &self,
        table: &Table,
        base: ListBase,
        scope: Option<&Scope>,
        slots: Option<&HashMap<String, Vec<ParsedNode>>>,
        stack: &mut Vec<String>,
    ) -> ParsedNode {
        let ListBase {
            node,
            children,
            source,
            extent,
            key,
        } = base;
        let tree_config = table.get("tree").expect("the tree section exists");
        assert_eq!(
            children.len(),
            1,
            "a for_each tree declares exactly one item template child"
        );
        let child = children
            .into_iter()
            .next()
            .expect("the tree template child exists");
        let extent = extent.expect("a virtualized tree requires item_extent");
        assert!(
            !table.contains_key("table"),
            "a for_each list declares either a table or a tree"
        );
        assert!(
            !table.contains_key("columns"),
            "a tree does not declare grid columns"
        );
        assert!(
            !table.contains_key("reorderable"),
            "a tree does not declare reorderable"
        );
        let config = tree_config.as_table().expect("the tree section is a table");
        for config_key in config.keys() {
            assert!(
                matches!(
                    config_key.as_str(),
                    "children" | "indent" | "default_expanded"
                ),
                "unknown tree property {config_key:?}"
            );
        }
        let children_field = config
            .get("children")
            .expect("a tree names its child list field")
            .as_str()
            .expect("the tree children field is a string")
            .to_string();
        let indent = config
            .get("indent")
            .map(|value| parse_number(&Value::from_toml(value.clone())))
            .unwrap_or(16.0);
        let default_expanded = config
            .get("default_expanded")
            .map(|value| value.as_bool().expect("default_expanded is a bool"))
            .unwrap_or(true);
        let template = into_template(child);
        let spec = TreeSpec::new(children_field, indent, default_expanded);
        let node = node.with_tree(source, extent, key, spec, template);
        let style = node.style();
        assert_eq!(
            style.overflow,
            Overflow::Scroll,
            "a tree is a scroll container"
        );
        assert_eq!(style.display, Display::Flex, "a tree uses flex layout");
        assert_eq!(
            style.direction,
            Direction::Column,
            "a tree scrolls vertically"
        );
        assert_eq!(
            style.justify,
            Justify::Start,
            "a tree starts its content at the origin"
        );
        assert_eq!(style.align, Align::Stretch, "a tree stretches its rows");
        assert_eq!(style.gap, 0.0, "a tree has no gap between rows");
        assert_eq!(style.padding, Edges::ZERO, "a tree uses no outer padding");
        let _ = (scope, slots, stack);
        ParsedNode {
            node,
            children: vec![],
        }
    }

    fn table_for_each(
        &self,
        table: &Table,
        base: ListBase,
        scope: Option<&Scope>,
        slots: Option<&HashMap<String, Vec<ParsedNode>>>,
        stack: &mut Vec<String>,
    ) -> ParsedNode {
        let ListBase {
            node,
            children,
            source,
            extent,
            key,
        } = base;
        let table_config = table.get("table").expect("the table section exists");
        assert!(
            !table.contains_key("columns"),
            "a table declares its columns inside the table section"
        );
        assert!(
            children.is_empty(),
            "a table declares table_header, table_row and table_cell templates instead of children"
        );
        let extent = extent.expect("a virtualized table requires item_extent");
        let config = table_config
            .as_table()
            .expect("the table section is a table");
        for config_key in config.keys() {
            assert!(
                matches!(
                    config_key.as_str(),
                    "columns"
                        | "header_height"
                        | "frozen_columns"
                        | "selectable"
                        | "column_width"
                        | "filter_height"
                        | "resizable_columns"
                        | "reorderable_columns"
                        | "row_selectable"
                ),
                "unknown table property {config_key:?}"
            );
        }
        let default_width = config
            .get("column_width")
            .map(|value| parse_number(&Value::from_toml(value.clone())))
            .unwrap_or(160.0);
        assert!(
            default_width > 0.0 && default_width.is_finite(),
            "a table column width is positive and finite"
        );
        let Toml::Array(column_items) =
            config.get("columns").expect("a table declares its columns")
        else {
            panic!("table columns is an array of column tables");
        };
        assert!(
            !column_items.is_empty(),
            "a table declares at least one column"
        );
        let columns: Vec<TableColumn> = column_items
            .iter()
            .map(|item| {
                let column = item.as_table().expect("a table column is a table");
                for column_key in column.keys() {
                    assert!(
                        matches!(
                            column_key.as_str(),
                            "field"
                                | "title"
                                | "width"
                                | "min_width"
                                | "max_width"
                                | "sortable"
                                | "editable"
                                | "filter"
                                | "validate"
                        ),
                        "unknown table column property {column_key:?}"
                    );
                }
                let field = column
                    .get("field")
                    .expect("a table column names its field")
                    .as_str()
                    .expect("a table column field is a string")
                    .to_string();
                let title = column
                    .get("title")
                    .map(|value| {
                        value
                            .as_str()
                            .expect("a table column title is a string")
                            .to_string()
                    })
                    .unwrap_or_else(|| field.clone());
                let width = column
                    .get("width")
                    .map(|value| parse_number(&Value::from_toml(value.clone())))
                    .unwrap_or(default_width);
                let min_width = column
                    .get("min_width")
                    .map(|value| parse_number(&Value::from_toml(value.clone())))
                    .unwrap_or_else(|| width.clamp(1.0, 32.0));
                let max_width = column
                    .get("max_width")
                    .map(|value| parse_number(&Value::from_toml(value.clone())));
                let sortable = column
                    .get("sortable")
                    .map(|value| value.as_bool().expect("column sortable is a bool"))
                    .unwrap_or(false);
                let editable = column
                    .get("editable")
                    .map(|value| value.as_bool().expect("column editable is a bool"))
                    .unwrap_or(false);
                let filter = column.get("filter").map(|value| {
                    Path::parse(value.as_str().expect("a column filter names a data path"))
                });
                let validation = column
                    .get("validate")
                    .map(|value| Validation::parse(&Value::from_toml(value.clone())));
                TableColumn::new(field, title, width, sortable)
                    .with_width_limits(min_width, max_width)
                    .with_editable(editable)
                    .with_filter(filter)
                    .with_validation(validation)
            })
            .collect();
        let header_height = config
            .get("header_height")
            .map(|value| parse_number(&Value::from_toml(value.clone())))
            .unwrap_or(extent);
        let filter_height = config
            .get("filter_height")
            .map(|value| parse_number(&Value::from_toml(value.clone())))
            .unwrap_or(header_height);
        let frozen_columns = config
            .get("frozen_columns")
            .map(|value| {
                let frozen = value.as_integer().expect("frozen_columns is an integer");
                assert!(frozen >= 0, "frozen_columns is non-negative");
                usize::try_from(frozen).expect("frozen_columns fits in usize")
            })
            .unwrap_or(0);
        let selectable = config
            .get("selectable")
            .map(|value| value.as_bool().expect("table selectable is a bool"))
            .unwrap_or(true);
        let resizable_columns = config
            .get("resizable_columns")
            .map(|value| value.as_bool().expect("resizable_columns is a bool"))
            .unwrap_or(true);
        let reorderable_columns = config
            .get("reorderable_columns")
            .map(|value| value.as_bool().expect("reorderable_columns is a bool"))
            .unwrap_or(true);
        let row_selectable = config
            .get("row_selectable")
            .map(|value| value.as_bool().expect("row_selectable is a bool"))
            .unwrap_or(false);
        let default_header = || NodeTemplate {
            node: Node::new_text(None, Template::parse("{column.title}")),
            children: Vec::new(),
        };
        let default_row = || NodeTemplate {
            node: Node::new_container(None),
            children: Vec::new(),
        };
        let default_cell = || NodeTemplate {
            node: Node::new_text(None, Template::parse("{value}")),
            children: Vec::new(),
        };
        let default_filter = || NodeTemplate {
            node: Node::new_text(None, Template::parse("{filter}"))
                .with_role(Some(Role::SearchInput)),
            children: Vec::new(),
        };
        let header = match table.get("table_header") {
            Some(value) => self.template_from_toml(value, "table_header", scope, slots, stack),
            None => default_header(),
        };
        let row = match table.get("table_row") {
            Some(value) => self.template_from_toml(value, "table_row", scope, slots, stack),
            None => default_row(),
        };
        let cell = match table.get("table_cell") {
            Some(value) => self.template_from_toml(value, "table_cell", scope, slots, stack),
            None => default_cell(),
        };
        let filter = match table.get("table_filter") {
            Some(value) => self.template_from_toml(value, "table_filter", scope, slots, stack),
            None => default_filter(),
        };
        assert_eq!(
            row.node.kind(),
            NodeKind::Container,
            "a table row template is a container node"
        );
        let spec = TableSpec::new(TableSpecBuilder {
            columns,
            templates: TableTemplates::new(header, row, cell),
            filter,
            header_height,
            row_extent: extent,
            frozen_columns,
            selectable,
            resizable_columns,
            reorderable_columns,
            row_selectable,
            filter_height,
        });
        let node = node.with_table(source, extent, key, spec);
        let style = node.style();
        assert_eq!(
            style.overflow,
            Overflow::Scroll,
            "a table is a scroll container"
        );
        assert_eq!(style.display, Display::Flex, "a table uses flex layout");
        assert_eq!(
            style.direction,
            Direction::Column,
            "a table scrolls vertically"
        );
        assert_eq!(
            style.justify,
            Justify::Start,
            "a table starts its content at the origin"
        );
        assert_eq!(style.align, Align::Stretch, "a table stretches its content");
        assert_eq!(style.gap, 0.0, "a table has no gap between children");
        assert_eq!(style.padding, Edges::ZERO, "a table uses no outer padding");
        ParsedNode {
            node,
            children: vec![],
        }
    }

    fn template_from_toml(
        &self,
        value: &Toml,
        key: &str,
        scope: Option<&Scope>,
        slots: Option<&HashMap<String, Vec<ParsedNode>>>,
        stack: &mut Vec<String>,
    ) -> NodeTemplate {
        let table = value
            .as_table()
            .unwrap_or_else(|| panic!("{key} is a node template table"));
        let parsed = self.node(table, scope, slots, &Naming::Keep, true, stack);
        into_template(parsed)
    }

    fn children(
        &self,
        table: &Table,
        scope: Option<&Scope>,
        slots: Option<&HashMap<String, Vec<ParsedNode>>>,
        naming: &Naming,
        stack: &mut Vec<String>,
    ) -> Vec<ParsedNode> {
        let mut result = Vec::new();
        let Some(value) = table.get("children") else {
            return result;
        };
        let Toml::Array(items) = value else {
            panic!("children must be an array of tables, found {value:?}");
        };
        for item in items {
            let child = item
                .as_table()
                .expect("every entry of children is a node table");
            if let Some(slot) = child.get("slot") {
                assert_eq!(
                    child.len(),
                    1,
                    "a slot placeholder declares only its slot name"
                );
                let name = slot.as_str().expect("a slot name is a string");
                let provided = slots.unwrap_or_else(|| {
                    panic!("the slot placeholder {name:?} appears inside a component definition")
                });
                if let Some(nodes) = provided.get(name) {
                    result.extend(nodes.iter().cloned());
                }
                continue;
            }
            result.push(self.node(child, scope, slots, naming, false, stack));
        }
        result
    }

    fn component_usage(
        &self,
        table: &Table,
        scope: Option<&Scope>,
        slots: Option<&HashMap<String, Vec<ParsedNode>>>,
        naming: &Naming,
        stack: &mut Vec<String>,
    ) -> ParsedNode {
        for key in table.keys() {
            assert!(
                matches!(key.as_str(), "component" | "props" | "children" | "name"),
                "unknown component usage property {key:?}"
            );
        }
        let component = table
            .get("component")
            .expect("a component usage names its component")
            .as_str()
            .expect("component is a string")
            .to_string();
        assert!(
            !stack.contains(&component),
            "the component {component:?} recursively references itself"
        );
        let usage_name = table
            .get("name")
            .map(|value| value.as_str().expect("name is a string").to_string());
        let effective_name = match naming {
            Naming::Keep => usage_name,
            Naming::Rename { prefix } => match (prefix, usage_name) {
                (Some(prefix), Some(name)) => Some(format!("{prefix}.{name}")),
                _ => None,
            },
        };
        let mut bindings = BTreeMap::new();
        if let Some(props) = table.get("props") {
            let props = props.as_table().expect("component props are a table");
            for (name, value) in props {
                assert!(!name.is_empty(), "component prop names are not empty");
                bindings.insert(name.clone(), parse_scope_binding(value));
            }
        }
        let mut slot_groups: HashMap<String, Vec<ParsedNode>> = HashMap::new();
        let slot_naming = Naming::Rename {
            prefix: effective_name.clone(),
        };
        if let Some(children) = table.get("children") {
            let Toml::Array(items) = children else {
                panic!("component usage children must be an array of tables");
            };
            for item in items {
                let mut child = item
                    .as_table()
                    .expect("every component usage child is a table")
                    .clone();
                let slot_name = match child.remove("slot") {
                    Some(value) => value
                        .as_str()
                        .expect("a slot assignment is a string")
                        .to_string(),
                    None => "default".to_string(),
                };
                let parsed = self.node(&child, scope, slots, &slot_naming, false, stack);
                slot_groups.entry(slot_name).or_default().push(parsed);
            }
        }
        let definition = self
            .components
            .get(&component)
            .unwrap_or_else(|| panic!("the component {component:?} is defined"));
        let props_scope = Scope::props(scope.cloned(), bindings);
        stack.push(component.clone());
        let expanded = self.node(
            definition,
            Some(&props_scope),
            Some(&slot_groups),
            &Naming::Rename {
                prefix: effective_name,
            },
            true,
            stack,
        );
        stack.pop();
        expanded
    }
}

fn node_name(table: &Table, naming: &Naming, root: bool) -> Option<String> {
    let declared = table
        .get("name")
        .map(|value| value.as_str().expect("name is a string").to_string());
    match naming {
        Naming::Keep => declared,
        Naming::Rename { prefix } => {
            if root {
                prefix.clone()
            } else {
                match (prefix, declared) {
                    (Some(prefix), Some(local)) => Some(format!("{prefix}.{local}")),
                    _ => None,
                }
            }
        }
    }
}

fn parse_scope_binding(value: &Toml) -> ScopeBinding {
    match value {
        Toml::String(text) if text.starts_with('{') && text.ends_with('}') && text.len() >= 2 => {
            ScopeBinding::Path(Path::parse(&text[1..text.len() - 1]))
        }
        Toml::String(text) => ScopeBinding::Template(Template::parse(text)),
        other => ScopeBinding::Literal(Value::from_toml(other.clone())),
    }
}

fn into_template(parsed: ParsedNode) -> NodeTemplate {
    NodeTemplate {
        node: parsed.node,
        children: parsed.children.into_iter().map(into_template).collect(),
    }
}

fn insert_child(document: &mut Document, parent: NodeId, parsed: ParsedNode) {
    let id = document.add_node(parent, parsed.node);
    for child in parsed.children {
        insert_child(document, id, child);
    }
}

const NODE_KEYS: &[&str] = &[
    "name",
    "kind",
    "text",
    "spans",
    "visible",
    "disabled",
    "validate",
    "focusable",
    "tab_index",
    "autofocus",
    "access_key",
    "keyboard_shortcut",
    "role",
    "label",
    "description",
    "href",
    "placeholder",
    "tooltip",
    "labelled_by",
    "described_by",
    "controls",
    "owns",
    "active_descendant",
    "error_message",
    "checked",
    "selected",
    "expanded",
    "value",
    "week_start",
    "options",
    "min",
    "max",
    "step",
    "jump",
    "on_change",
    "on_focus",
    "on_blur",
    "on_hover",
    "on_leave",
    "on_scroll",
    "on_submit",
    "on_pointer_down",
    "on_pointer_move",
    "on_pointer_up",
    "on_pointer_cancel",
    "on_pinch",
    "on_rotate",
    "on_pan",
    "on_double_tap",
    "on_key_down",
    "on_key_up",
    "on_animation_end",
    "multiselectable",
    "sort",
    "required",
    "read_only",
    "live",
    "spellcheck",
    "animation",
    "states",
    "variants",
    "transition",
    "children",
    "display",
    "direction",
    "justify",
    "align",
    "align_content",
    "align_self",
    "justify_items",
    "justify_self",
    "flex_wrap",
    "flex_basis",
    "flex_line_count",
    "box_sizing",
    "field_sizing",
    "starting_style",
    "float",
    "clear",
    "aspect_ratio",
    "gap",
    "row_gap",
    "column_gap",
    "grid_template_columns",
    "grid_template_rows",
    "grid_auto_columns",
    "grid_auto_rows",
    "grid_auto_flow",
    "grid_template_areas",
    "grid_column",
    "grid_row",
    "grid_area",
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
    "border_style",
    "scrollbar_color",
    "flex_grow",
    "flex_shrink",
    "order",
    "position",
    "visibility",
    "pointer_events",
    "z_index",
    "top",
    "right",
    "bottom",
    "left",
    "translate_x",
    "translate_y",
    "rotate",
    "scale_x",
    "scale_y",
    "skew_x",
    "skew_y",
    "transform_origin_x",
    "transform_origin_y",
    "overflow",
    "scroll_snap_type",
    "scroll_snap_align",
    "scroll_padding",
    "scroll_margin",
    "overscroll_behavior",
    "background",
    "border_gradient",
    "path",
    "clip_path",
    "mask",
    "mask_mode",
    "box_shadow",
    "radius",
    "opacity",
    "blur",
    "backdrop_blur",
    "filter",
    "backdrop_filter",
    "focus_ring_color",
    "focus_ring_width",
    "focus_ring_offset",
    "blend_mode",
    "search_highlight_color",
    "search_highlight_current_color",
    "color",
    "font_size",
    "line_height",
    "font_family",
    "font_weight",
    "font_style",
    "font_stretch",
    "font_features",
    "font_variations",
    "text_decoration",
    "text_decoration_color",
    "text_align",
    "text_direction",
    "wrap",
    "letter_spacing",
    "word_spacing",
    "max_lines",
    "text_overflow",
    "pointer",
    "cursor",
    "cursor_image",
    "cursor_hotspot_x",
    "cursor_hotspot_y",
    "view_transition_name",
    "visibility",
    "pointer_events",
    "variables",
    "for_each",
    "item_extent",
    "columns",
    "item_key",
    "table",
    "table_header",
    "table_row",
    "table_cell",
    "table_filter",
    "tree",
    "on_click",
    "on_drop",
    "on_reorder",
    "reorderable",
    "window_action",
    "drop_target",
    "modal",
    "drag_source",
    "popover",
    "keys",
    "menu",
    "context_menu",
];

fn parse_node_references(table: &Table, key: &str) -> Vec<String> {
    match table.get(key) {
        None => Vec::new(),
        Some(Toml::String(name)) => {
            assert!(!name.is_empty(), "{key} names a non-empty document node");
            vec![name.clone()]
        }
        Some(Toml::Array(items)) => {
            assert!(!items.is_empty(), "{key} lists at least one document node");
            items
                .iter()
                .map(|item| {
                    let name = item
                        .as_str()
                        .unwrap_or_else(|| panic!("{key} entries are node names, found {item:?}"));
                    assert!(!name.is_empty(), "{key} names a non-empty document node");
                    name.to_string()
                })
                .collect()
        }
        Some(other) => panic!("{key} is a node name or a list of node names, found {other:?}"),
    }
}

fn parse_optional_node_reference(table: &Table, key: &str) -> Option<String> {
    let references = parse_node_references(table, key);
    assert!(
        references.len() <= 1,
        "{key} names at most one document node"
    );
    references.into_iter().next()
}

fn parse_node(table: &Table, scope: Option<&Scope>, name: Option<String>) -> Node {
    for key in table.keys() {
        assert!(
            NODE_KEYS.contains(&key.as_str()) || is_style_property(key),
            "unknown node property {key:?}"
        );
    }
    let role = table.get("role").map(|value| parse_role(parse_name(value)));
    let kind = if role == Some(Role::Select) {
        assert!(
            !table.contains_key("text") && !table.contains_key("spans"),
            "a select node derives its text from its options"
        );
        NodeKind::Text
    } else if role.is_some_and(Role::is_temporal_input) {
        assert!(
            !table.contains_key("text") && !table.contains_key("spans"),
            "a temporal input node derives its text from its value"
        );
        NodeKind::Text
    } else {
        match table.get("kind") {
            Some(value) => match value.as_str().expect("kind is a string") {
                "container" | "box" => NodeKind::Container,
                "text" => NodeKind::Text,
                other => panic!("unknown node kind {other:?}"),
            },
            None if table.contains_key("text") || table.contains_key("spans") => NodeKind::Text,
            None => NodeKind::Container,
        }
    };
    let select_options = table.get("options").map(|value| match value {
        Toml::String(_) => Binding::parse_toml(value),
        Toml::Array(_) => Binding::Literal(Value::from_toml(value.clone())),
        other => panic!("select options is a data path or an array, found {other:?}"),
    });
    assert_eq!(
        role == Some(Role::Select),
        select_options.is_some(),
        "the select role and options property require each other"
    );
    let node = match kind {
        NodeKind::Container => {
            assert!(
                !table.contains_key("text") && !table.contains_key("spans"),
                "a container node cannot carry text"
            );
            Node::new_container(name)
        }
        NodeKind::Text => {
            if role.is_some_and(|role| role.is_select() || role.is_temporal_input()) {
                Node::new_text(name, Template::literal(""))
            } else {
                assert!(
                    !(table.contains_key("text") && table.contains_key("spans")),
                    "a text node declares text or spans, not both"
                );
                if let Some(value) = table.get("spans") {
                    let spans = parse_spans(value);
                    let first = spans[0].text.clone();
                    Node::new_text(name, first).with_spans(spans)
                } else {
                    let text = table
                        .get("text")
                        .expect("a text node carries text or spans")
                        .as_str()
                        .expect("text is a string");
                    Node::new_text(name, Template::parse(text))
                }
            }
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
    let validation = table
        .get("validate")
        .map(|value| Validation::parse(&Value::from_toml(value.clone())));
    if let Some(rule) = &validation {
        let allowed = kind == NodeKind::Text
            || role.is_some_and(|role| {
                role.is_text_input()
                    || role.is_select()
                    || role.is_temporal_input()
                    || role.is_toggle()
            });
        assert!(
            allowed,
            "a validation rule targets a text input, temporal input, select or toggle node"
        );
        if role.is_some_and(|role| Role::is_toggle(role) || role.is_temporal_input()) {
            assert!(
                !rule.text_rules(),
                "a toggle or temporal input validation only declares required"
            );
        }
    }
    let focusable = table
        .get("focusable")
        .map(|value| value.as_bool().expect("focusable is a bool"))
        .unwrap_or(false);
    let tab_index = table.get("tab_index").map(|value| {
        i32::try_from(value.as_integer().expect("tab_index is an integer"))
            .expect("tab_index fits in a 32-bit integer")
    });
    let autofocus = table
        .get("autofocus")
        .map(|value| value.as_bool().expect("autofocus is a bool"))
        .unwrap_or(false);
    let access_key = table.get("access_key").map(|value| {
        let key = value.as_str().expect("access_key is a string");
        assert_eq!(
            key.chars().count(),
            1,
            "access_key is a single character, found {key:?}"
        );
        key.to_string()
    });
    let keyboard_shortcut = table.get("keyboard_shortcut").map(|value| {
        let shortcut = value.as_str().expect("keyboard_shortcut is a string");
        assert!(
            !shortcut.is_empty(),
            "keyboard_shortcut is a non-empty display string"
        );
        shortcut.to_string()
    });
    let label = table
        .get("label")
        .map(|value| Template::parse(value.as_str().expect("label is a string template")));
    let states = match table.get("states") {
        Some(value) => parse_states(value.as_table().expect("states is a table of state tables")),
        None => StateStyles::default(),
    };
    let variants = match table.get("variants") {
        Some(value) => parse_variants(
            value
                .as_table()
                .expect("variants is a table of style tables"),
        ),
        None => BTreeMap::new(),
    };
    let (transition, transition_discrete) = match table.get("transition") {
        Some(value) => parse_transition(value.as_table().expect("transition is a table")),
        None => (Transition::Instant, false),
    };
    let starting_style = table.get("starting_style").map(|value| {
        parse_style_layer(
            value
                .as_table()
                .expect("starting_style is a table of style properties"),
        )
    });
    let description = table
        .get("description")
        .map(|value| Template::parse(value.as_str().expect("description is a string template")));
    let placeholder = table
        .get("placeholder")
        .map(|value| Template::parse(value.as_str().expect("placeholder is a string template")));
    let href = table
        .get("href")
        .map(|value| Template::parse(value.as_str().expect("href is a string template")));
    if href.is_some() {
        assert_eq!(
            role,
            Some(Role::Link),
            "an href property requires the link role"
        );
    }
    let tooltip = table
        .get("tooltip")
        .map(|value| Template::parse(value.as_str().expect("tooltip is a string template")));
    let relations = NodeRelations {
        labelled_by: parse_node_references(table, "labelled_by"),
        described_by: parse_node_references(table, "described_by"),
        controls: parse_node_references(table, "controls"),
        owns: parse_node_references(table, "owns"),
        active_descendant: parse_optional_node_reference(table, "active_descendant"),
        error_message: parse_optional_node_reference(table, "error_message"),
    };
    let checked = table.get("checked").map(Binding::parse_toml);
    let selected = table.get("selected").map(Binding::parse_toml);
    let expanded = table.get("expanded").map(Binding::parse_toml);
    let temporal_input = role.is_some_and(Role::is_temporal_input);
    let value = match table.get("value") {
        Some(value) if temporal_input => Some(parse_temporal_binding(
            role.expect("the role exists"),
            value,
        )),
        Some(value) => Some(Binding::parse_toml(value)),
        None => None,
    };
    let min = match table.get("min") {
        Some(value) if temporal_input => Some(parse_temporal_binding(
            role.expect("the role exists"),
            value,
        )),
        Some(value) => Some(Binding::parse_toml(value)),
        None => None,
    };
    let max = match table.get("max") {
        Some(value) if temporal_input => Some(parse_temporal_binding(
            role.expect("the role exists"),
            value,
        )),
        Some(value) => Some(Binding::parse_toml(value)),
        None => None,
    };
    let step = table.get("step").map(Binding::parse_toml);
    let jump = table.get("jump").map(Binding::parse_toml);
    let week_start = match table.get("week_start") {
        Some(value) => {
            let name = value.as_str().expect("week_start is a weekday name");
            spes_data::parse_weekday(name)
                .unwrap_or_else(|| panic!("unknown week start weekday {name:?}"))
        }
        None => spes_data::Weekday::Monday,
    };
    let handlers: Vec<(NodeEvent, String)> = NodeEvent::ALL
        .into_iter()
        .filter_map(|event| {
            table.get(event.property()).map(|value| {
                let action = value
                    .as_str()
                    .unwrap_or_else(|| panic!("{} is an action name", event.property()));
                (event, action.to_string())
            })
        })
        .collect();
    if table.contains_key("on_submit") {
        assert_eq!(
            role,
            Some(Role::Form),
            "an on_submit handler requires the form role"
        );
    }
    let multiselectable = table
        .get("multiselectable")
        .map(|value| value.as_bool().expect("multiselectable is a bool"))
        .unwrap_or(false);
    let sort = table
        .get("sort")
        .map(|value| Template::parse(value.as_str().expect("sort is a string template")));
    let required = table
        .get("required")
        .map(|value| value.as_bool().expect("required is a bool"))
        .unwrap_or(false);
    let read_only = table
        .get("read_only")
        .map(Binding::parse_toml)
        .unwrap_or(Binding::Literal(Value::Bool(false)));
    let live = match table.get("live") {
        None => LiveRegion::Off,
        Some(value) => match value.as_str().expect("live is a string") {
            "off" => LiveRegion::Off,
            "polite" => LiveRegion::Polite,
            "assertive" => LiveRegion::Assertive,
            other => panic!("unknown live region {other:?}"),
        },
    };
    let spellcheck = table
        .get("spellcheck")
        .map(|value| value.as_bool().expect("spellcheck is a bool"))
        .unwrap_or(false);
    if spellcheck {
        assert!(
            role.is_some_and(|role| role.is_text_input() && !role.is_password()),
            "spellcheck targets an editable text input other than a password input"
        );
    }
    let animation = table
        .get("animation")
        .map(|value| value.as_str().expect("animation is a name").to_string());
    let reorderable = table
        .get("reorderable")
        .map(|value| value.as_bool().expect("reorderable is a bool"))
        .unwrap_or(false);
    let window_action = table
        .get("window_action")
        .map(|value| WindowAction::parse(value.as_str().expect("window_action is a string")))
        .unwrap_or_default();
    let drop_target = table
        .get("drop_target")
        .map(|value| value.as_bool().expect("drop_target is a bool"))
        .unwrap_or(false);
    let modal = table
        .get("modal")
        .map(|value| value.as_bool().expect("modal is a bool"))
        .unwrap_or(false);
    let drag_source = table.get("drag_source").map(|value| {
        crate::drag::parse_drag_source(value.as_table().expect("drag_source is a table"))
    });
    let popover = table
        .get("popover")
        .map(|value| parse_popover(value.as_table().expect("popover is a table")));
    let menu = table
        .get("menu")
        .map(|value| value.as_str().expect("menu is a menu name").to_string());
    let context_menu = table.get("context_menu").map(|value| {
        value
            .as_str()
            .expect("context_menu is a menu name")
            .to_string()
    });
    let keymap = match table.get("keys") {
        Some(value) => parse_keymap(value.as_table().expect("keys is a table of chords")),
        None => HashMap::new(),
    };
    let layer = parse_node_style(table);
    let mut node = node
        .with_base_layer(layer)
        .with_states(states)
        .with_variants(variants)
        .with_transition(transition)
        .with_transition_discrete(transition_discrete)
        .with_starting_style(starting_style)
        .with_visible(visible)
        .with_disabled(disabled)
        .with_validation(validation)
        .with_focusable(focusable)
        .with_tab_index(tab_index)
        .with_autofocus(autofocus)
        .with_access_key(access_key)
        .with_keyboard_shortcut(keyboard_shortcut)
        .with_role(role)
        .with_select(select_options)
        .with_label(label)
        .with_description(description)
        .with_href(href)
        .with_placeholder(placeholder)
        .with_tooltip(tooltip)
        .with_relations(relations)
        .with_checked(checked)
        .with_selected(selected)
        .with_expanded(expanded)
        .with_range(value, min, max, step, jump)
        .with_week_start(week_start)
        .with_multiselectable(multiselectable)
        .with_sort(sort)
        .with_required(required)
        .with_read_only_binding(read_only)
        .with_live(live)
        .with_spellcheck(spellcheck)
        .with_animation(animation)
        .with_reorderable(reorderable)
        .with_window_action(window_action)
        .with_drop_target(drop_target)
        .with_modal(modal)
        .with_drag_source(drag_source)
        .with_popover(popover)
        .with_keymap(keymap)
        .with_menu(menu)
        .with_context_menu(context_menu);
    for (event, action) in handlers {
        node = node.with_handler(event, Some(action));
    }
    node.set_scope(scope.cloned());
    node
}

fn parse_spans(value: &Toml) -> Vec<TextSpan> {
    let Toml::Array(items) = value else {
        panic!("spans must be an array of tables, found {value:?}");
    };
    assert!(!items.is_empty(), "spans declares at least one span");
    items
        .iter()
        .map(|item| {
            let table = item.as_table().expect("a text span is a table");
            let mut text = None;
            let mut style = StylePatch::default();
            let mut bindings = Vec::new();
            for (key, value) in table {
                if key == "text" {
                    text = Some(Template::parse(
                        value.as_str().expect("span text is a string template"),
                    ));
                    continue;
                }
                assert!(
                    is_text_style_property(key),
                    "unknown text span property {key:?}"
                );
                let property = canonical_property(key);
                if let Some(dynamic) = dynamic_binding(value) {
                    bindings.push(style_binding(property, dynamic));
                } else {
                    let parsed = Value::from_toml(value.clone());
                    if crate::style::value_uses_variables(&parsed) {
                        bindings.push(StyleBinding::Value {
                            property,
                            value: parsed,
                        });
                    } else {
                        apply_text_style_property(&mut style, key, &parsed);
                    }
                }
            }
            TextSpan {
                text: text.expect("a text span defines text"),
                style: style.text_patch(),
                bindings,
            }
        })
        .collect()
}

fn parse_temporal_binding(role: Role, value: &Toml) -> Binding {
    match role {
        Role::DateInput => parse_date_binding(value),
        Role::TimeInput => parse_time_binding(value),
        Role::DateTimeInput => parse_datetime_binding(value),
        _ => panic!("the role {role:?} is not a temporal input"),
    }
}

fn parse_date_binding(value: &Toml) -> Binding {
    match value {
        Toml::String(text) => {
            if text.starts_with('{') && text.ends_with('}') && text.len() >= 2 {
                Binding::Path(Path::parse(&text[1..text.len() - 1]))
            } else {
                let date = spes_data::parse_date(text).unwrap_or_else(|| {
                    panic!("a date input bound {text:?} is an ISO calendar date")
                });
                Binding::Literal(Value::Date(date))
            }
        }
        Toml::Datetime(_) => match Value::from_toml(value.clone()) {
            Value::Date(date) => Binding::Literal(Value::Date(date)),
            other => panic!("a date input bound is a calendar date, found {other:?}"),
        },
        other => panic!("a date input bound is an ISO date string or a data path, found {other:?}"),
    }
}

fn parse_time_binding(value: &Toml) -> Binding {
    match value {
        Toml::String(text) => {
            if text.starts_with('{') && text.ends_with('}') && text.len() >= 2 {
                Binding::Path(Path::parse(&text[1..text.len() - 1]))
            } else {
                let time = spes_data::parse_time(text)
                    .unwrap_or_else(|| panic!("a time input bound {text:?} is an ISO clock time"));
                Binding::Literal(Value::Time(time))
            }
        }
        Toml::Datetime(_) => match Value::from_toml(value.clone()) {
            Value::Time(time) => Binding::Literal(Value::Time(time)),
            other => panic!("a time input bound is a clock time, found {other:?}"),
        },
        other => {
            panic!("a time input bound is an ISO time string or a data path, found {other:?}")
        }
    }
}

fn parse_datetime_binding(value: &Toml) -> Binding {
    match value {
        Toml::String(text) => {
            if text.starts_with('{') && text.ends_with('}') && text.len() >= 2 {
                Binding::Path(Path::parse(&text[1..text.len() - 1]))
            } else {
                let datetime = spes_data::parse_datetime(text).unwrap_or_else(|| {
                    panic!("a datetime input bound {text:?} is an ISO date and time")
                });
                Binding::Literal(Value::DateTime(datetime))
            }
        }
        Toml::Datetime(_) => match Value::from_toml(value.clone()) {
            Value::DateTime(datetime) => Binding::Literal(Value::DateTime(datetime)),
            other => panic!("a datetime input bound is a date and time, found {other:?}"),
        },
        other => {
            panic!(
                "a datetime input bound is an ISO datetime string or a data path, found {other:?}"
            )
        }
    }
}

fn parse_keymap(table: &Table) -> HashMap<KeyChord, String> {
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

fn parse_popover(table: &Table) -> PopoverSpec {
    for key in table.keys() {
        assert!(
            matches!(
                key.as_str(),
                "anchor"
                    | "placement"
                    | "offset"
                    | "margin"
                    | "flip"
                    | "shift"
                    | "dismissible"
                    | "focus"
                    | "on_dismiss"
            ),
            "unknown popover property {key:?}"
        );
    }
    let anchor = table
        .get("anchor")
        .expect("a popover names its anchor node")
        .as_str()
        .expect("a popover anchor is a node name")
        .to_string();
    let mut spec = PopoverSpec::new(anchor);
    if let Some(value) = table.get("placement") {
        spec = spec.with_placement(PopoverPlacement::parse(
            value.as_str().expect("a popover placement is a string"),
        ));
    }
    if let Some(value) = table.get("offset") {
        spec = spec.with_offset(parse_number(&Value::from_toml(value.clone())));
    }
    if let Some(value) = table.get("margin") {
        spec = spec.with_margin(parse_number(&Value::from_toml(value.clone())));
    }
    if let Some(value) = table.get("flip") {
        spec = spec.with_flip(value.as_bool().expect("popover flip is a bool"));
    }
    if let Some(value) = table.get("shift") {
        spec = spec.with_shift(value.as_bool().expect("popover shift is a bool"));
    }
    if let Some(value) = table.get("dismissible") {
        spec = spec.with_dismissible(value.as_bool().expect("popover dismissible is a bool"));
    }
    if let Some(value) = table.get("focus") {
        spec = spec.with_focus(value.as_bool().expect("popover focus is a bool"));
    }
    if let Some(value) = table.get("on_dismiss") {
        spec = spec.with_on_dismiss(Some(
            value
                .as_str()
                .expect("a popover dismissal handler names an action")
                .to_string(),
        ));
    }
    spec
}

fn parse_states(table: &Table) -> StateStyles {
    let mut states = StateStyles::default();
    for (key, value) in table {
        let layer = parse_style_layer(
            value
                .as_table()
                .unwrap_or_else(|| panic!("state {key:?} must be a table")),
        );
        match key.as_str() {
            "hover" => states.hover = Some(Box::new(layer)),
            "active" => states.active = Some(Box::new(layer)),
            "focus" => states.focus = Some(Box::new(layer)),
            "disabled" => states.disabled = Some(Box::new(layer)),
            "invalid" => states.invalid = Some(Box::new(layer)),
            "dragover" => states.dragover = Some(Box::new(layer)),
            other => panic!("unknown interaction state {other:?}"),
        }
    }
    states
}

fn parse_variants(table: &Table) -> BTreeMap<String, StyleLayer> {
    table
        .iter()
        .map(|(query, value)| {
            assert!(!query.is_empty(), "a variant names a query");
            let layer = parse_style_layer(
                value
                    .as_table()
                    .unwrap_or_else(|| panic!("variant {query:?} must be a table")),
            );
            (query.clone(), layer)
        })
        .collect()
}

fn parse_style_layer(table: &Table) -> StyleLayer {
    let mut layer = StyleLayer::default();
    for (key, value) in table {
        if key == "variables" {
            parse_variables(&mut layer, value);
            continue;
        }
        parse_style_entry(&mut layer, key, value, is_style_property);
    }
    layer
}

fn parse_variables(layer: &mut StyleLayer, value: &Toml) {
    let table = value
        .as_table()
        .unwrap_or_else(|| panic!("variables is a table, found {value:?}"));
    for (raw_name, value) in table {
        let name = raw_name.strip_prefix("--").unwrap_or(raw_name);
        assert!(
            !name.is_empty(),
            "a variable name is non-empty after the optional -- prefix"
        );
        if let Some(Toml::String(text)) = Some(value)
            && text.starts_with('{')
            && text.ends_with('}')
            && text.len() >= 2
        {
            layer.variable_bindings.push(VariableBinding {
                name: name.to_string(),
                binding: Binding::parse_toml(value),
            });
            continue;
        }
        layer
            .patch
            .variables
            .get_or_insert_with(BTreeMap::new)
            .insert(name.to_string(), Value::from_toml(value.clone()));
    }
}

fn parse_node_style(table: &Table) -> StyleLayer {
    let mut layer = StyleLayer::default();
    for (key, value) in table {
        match key.as_str() {
            "variables" => parse_variables(&mut layer, value),
            "name" | "kind" | "text" | "spans" | "visible" | "disabled" | "validate"
            | "focusable" | "tab_index" | "autofocus" | "access_key" | "keyboard_shortcut"
            | "role" | "label" | "description" | "href" | "placeholder" | "tooltip"
            | "labelled_by" | "described_by" | "controls" | "owns" | "active_descendant"
            | "error_message" | "checked" | "selected" | "expanded" | "value" | "week_start"
            | "options" | "min" | "max" | "step" | "jump" | "on_change" | "on_focus"
            | "on_blur" | "on_hover" | "on_leave" | "on_scroll" | "on_submit"
            | "on_pointer_down" | "on_pointer_move" | "on_pointer_up" | "on_pointer_cancel"
            | "on_pinch" | "on_rotate" | "on_pan" | "on_double_tap" | "on_key_down"
            | "on_key_up" | "on_animation_end" | "multiselectable" | "sort" | "required"
            | "read_only" | "live" | "spellcheck" | "animation" | "states" | "variants"
            | "transition" | "starting_style" | "children" | "for_each" | "item_extent"
            | "columns" | "item_key" | "table" | "table_header" | "table_row" | "table_cell"
            | "table_filter" | "tree" | "on_click" | "on_drop" | "on_reorder" | "reorderable"
            | "window_action" | "drop_target" | "modal" | "drag_source" | "popover" | "keys"
            | "menu" | "context_menu" => {}
            _ => parse_style_entry(&mut layer, key, value, is_style_property),
        }
    }
    layer
}

fn parse_style_entry(layer: &mut StyleLayer, key: &str, value: &Toml, allowed: fn(&str) -> bool) {
    assert!(allowed(key), "unknown style property {key:?}");
    let property = canonical_property(key);
    if let Some(dynamic) = dynamic_binding(value) {
        layer.bindings.push(style_binding(property, dynamic));
        return;
    }
    let parsed = Value::from_toml(value.clone());
    if crate::style::value_uses_variables(&parsed) {
        layer.bindings.push(StyleBinding::Value {
            property,
            value: parsed,
        });
        return;
    }
    apply_style_property(&mut layer.patch, key, &parsed);
}

enum DynamicBinding {
    Path { path: Path, scoped: bool },
    Expression(Expression),
}

fn style_binding(property: &'static str, binding: DynamicBinding) -> StyleBinding {
    match binding {
        DynamicBinding::Path { path, scoped } => StyleBinding::Path {
            property,
            path,
            scoped,
        },
        DynamicBinding::Expression(expression) => StyleBinding::Expression {
            property,
            expression,
        },
    }
}

fn dynamic_binding(value: &Toml) -> Option<DynamicBinding> {
    let Toml::String(text) = value else {
        return None;
    };
    if text.starts_with('{') && text.ends_with('}') && text.len() >= 2 {
        let inner = &text[1..text.len() - 1];
        if let Some(expression) = inner.trim_start().strip_prefix('=') {
            return Some(DynamicBinding::Expression(Expression::parse(expression)));
        }
        assert!(!inner.is_empty(), "a style binding names a data path");
        return Some(DynamicBinding::Path {
            path: Path::parse(inner),
            scoped: true,
        });
    }
    None
}

fn parse_var_call(text: &str) -> Option<(String, Option<String>)> {
    let trimmed = text.trim();
    let end = var_call_end(trimmed, 0)?;
    if end != trimmed.len() {
        return None;
    }
    let inner = &trimmed[4..end - 1];
    Some(split_var_arguments(inner))
}

fn var_call_end(text: &str, start: usize) -> Option<usize> {
    if !text[start..].starts_with("var(") {
        return None;
    }
    let bytes = text.as_bytes();
    let mut depth = 1usize;
    let mut index = start + 4;
    while index < bytes.len() {
        match bytes[index] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index + 1);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn split_var_arguments(inner: &str) -> (String, Option<String>) {
    let bytes = inner.as_bytes();
    let mut depth = 0usize;
    let mut comma = None;
    for (index, byte) in bytes.iter().copied().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => {
                assert!(depth > 0, "a var() fallback closes balanced parentheses");
                depth -= 1;
            }
            b',' if depth == 0 => {
                comma = Some(index);
                break;
            }
            _ => {}
        }
    }
    let (name, fallback) = match comma {
        Some(index) => (&inner[..index], Some(&inner[index + 1..])),
        None => (inner, None),
    };
    let name = name.trim();
    let name = name.strip_prefix("--").unwrap_or(name);
    assert!(
        !name.is_empty(),
        "a var() reference names a non-empty variable"
    );
    let fallback = fallback.map(|fallback| {
        let fallback = fallback.trim();
        assert!(!fallback.is_empty(), "a var() fallback is non-empty");
        fallback.to_string()
    });
    (name.to_string(), fallback)
}

fn parse_css_scalar(text: &str) -> Value {
    let trimmed = text.trim();
    if let Some(inner) = trimmed
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .or_else(|| {
            trimmed
                .strip_prefix('\'')
                .and_then(|rest| rest.strip_suffix('\''))
        })
    {
        return Value::Text(inner.to_string());
    }
    match trimmed {
        "true" => return Value::Bool(true),
        "false" => return Value::Bool(false),
        _ => {}
    }
    if let Ok(number) = trimmed.parse::<i64>() {
        return Value::Int(number);
    }
    if let Ok(number) = trimmed.parse::<f64>()
        && number.is_finite()
        && (trimmed.contains('.') || trimmed.contains('e') || trimmed.contains('E'))
    {
        return Value::Float(number);
    }
    Value::Text(trimmed.to_string())
}

fn canonical_property(key: &str) -> &'static str {
    STYLE_PROPERTIES
        .iter()
        .find(|property| **property == key)
        .unwrap_or_else(|| panic!("unknown style property {key:?}"))
}

pub(crate) fn apply_style_bindings(
    style: &mut Style,
    bindings: &[StyleBinding],
    store: &Store,
    scope: Option<&Scope>,
) {
    let variables = style.variables.clone();
    for binding in bindings {
        let value = binding.resolve(store, scope, &variables);
        let mut patch = StylePatch::default();
        apply_style_property_with_variables(
            &mut patch,
            binding.property(),
            &value,
            &variables,
            store,
        );
        patch.apply(style);
    }
}

pub(crate) fn apply_style_layer(
    style: &mut Style,
    layer: &StyleLayer,
    store: &Store,
    scope: Option<&Scope>,
) {
    let mut variables = style.variables.clone();
    if let Some(own) = &layer.patch.variables {
        for (name, value) in own {
            variables.insert(name.clone(), value.clone());
        }
    }
    for variable in &layer.variable_bindings {
        let value = variable.binding.resolve_scoped(store, scope).into_owned();
        variables.insert(variable.name.clone(), value);
    }
    let resolved = resolve_variables(&variables, store);
    layer.patch.apply(style);
    style.variables = resolved.clone();
    apply_style_bindings(style, &layer.bindings, store, scope);
}

struct VariableEnvironment<'a> {
    raw: &'a BTreeMap<String, Value>,
    store: &'a Store,
    memo: BTreeMap<String, Value>,
    stack: Vec<String>,
}

impl VariableEnvironment<'_> {
    fn resolve_value(&mut self, value: Value) -> Value {
        match value {
            Value::Text(text) => self.resolve_text(&text),
            Value::List(items) => Value::List(
                items
                    .into_iter()
                    .map(|item| self.resolve_value(item))
                    .collect(),
            ),
            Value::Table(table) => Value::Table(
                table
                    .into_iter()
                    .map(|(key, value)| (key, self.resolve_value(value)))
                    .collect(),
            ),
            other => other,
        }
    }

    fn resolve_text(&mut self, text: &str) -> Value {
        let trimmed = text.trim();
        if let Some(name) = trimmed.strip_prefix('$')
            && !name.is_empty()
            && name.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.')
            })
        {
            return self.resolve_reference(name);
        }
        if let Some((name, fallback)) = parse_var_call(trimmed) {
            return self.resolve_var(&name, fallback.as_deref());
        }
        if text.contains("var(") {
            return Value::Text(self.substitute(text));
        }
        Value::Text(text.to_string())
    }

    fn resolve_reference(&mut self, name: &str) -> Value {
        if self.raw.contains_key(name) {
            return self.resolve_name(name);
        }
        self.store
            .expect(&Path::parse(&format!("theme.{name}")))
            .clone()
    }

    fn resolve_var(&mut self, name: &str, fallback: Option<&str>) -> Value {
        if let Some(value) = self.raw.get(name)
            && !matches!(value, Value::Null)
        {
            return self.resolve_name(name);
        }
        match fallback {
            Some(fallback) => {
                let value = parse_css_scalar(fallback);
                self.resolve_value(value)
            }
            None => panic!("the variable {name:?} is not defined"),
        }
    }

    fn resolve_name(&mut self, name: &str) -> Value {
        if let Some(value) = self.memo.get(name) {
            return value.clone();
        }
        let raw = self
            .raw
            .get(name)
            .unwrap_or_else(|| panic!("the variable {name:?} is not defined"))
            .clone();
        if self.stack.iter().any(|candidate| candidate == name) {
            let mut chain = self.stack.join(" -> ");
            chain.push_str(" -> ");
            chain.push_str(name);
            panic!("variable reference cycle: {chain}");
        }
        self.stack.push(name.to_string());
        let value = self.resolve_value(raw);
        self.stack.pop();
        self.memo.insert(name.to_string(), value.clone());
        value
    }

    fn substitute(&mut self, text: &str) -> String {
        let mut output = String::with_capacity(text.len());
        let mut cursor = 0usize;
        while cursor < text.len() {
            let Some(relative) = text[cursor..].find("var(") else {
                output.push_str(&text[cursor..]);
                break;
            };
            let start = cursor + relative;
            output.push_str(&text[cursor..start]);
            let end = var_call_end(text, start)
                .unwrap_or_else(|| panic!("a var() call closes its parentheses in {text:?}"));
            let (name, fallback) = split_var_arguments(&text[start + 4..end - 1]);
            let value = self.resolve_var(&name, fallback.as_deref());
            output.push_str(&css_value_text(&value));
            cursor = end;
        }
        output
    }
}

fn css_value_text(value: &Value) -> String {
    match value {
        Value::Text(text) => text.clone(),
        Value::Int(number) => number.to_string(),
        Value::Float(number) => number.to_string(),
        Value::Bool(flag) => flag.to_string(),
        other => panic!("the value {other:?} cannot be substituted into a string"),
    }
}

pub(crate) fn resolve_variables(
    raw: &BTreeMap<String, Value>,
    store: &Store,
) -> BTreeMap<String, Value> {
    if raw.is_empty() {
        return BTreeMap::new();
    }
    let mut environment = VariableEnvironment {
        raw,
        store,
        memo: BTreeMap::new(),
        stack: Vec::new(),
    };
    let mut resolved = BTreeMap::new();
    for name in raw.keys() {
        let value = environment.resolve_name(name);
        resolved.insert(name.clone(), value);
    }
    resolved
}

pub(crate) fn resolve_variable_value(
    store: &Store,
    variables: &BTreeMap<String, Value>,
    value: Value,
) -> Value {
    let mut environment = VariableEnvironment {
        raw: variables,
        store,
        memo: BTreeMap::new(),
        stack: Vec::new(),
    };
    environment.resolve_value(value)
}

pub(crate) fn apply_style_property_with_variables(
    patch: &mut StylePatch,
    key: &str,
    value: &Value,
    variables: &BTreeMap<String, Value>,
    store: &Store,
) {
    if crate::style::value_uses_variables(value) {
        let resolved = resolve_variable_value(store, variables, value.clone());
        apply_style_property(patch, key, &resolved);
        return;
    }
    apply_style_property(patch, key, value);
}

pub(crate) fn apply_text_style_property(patch: &mut StylePatch, key: &str, value: &Value) {
    assert!(
        is_text_style_property(key),
        "the style property {key:?} is not a text style property"
    );
    apply_style_property(patch, key, value);
}

pub fn text_style_patch_from_properties(properties: &BTreeMap<String, Value>) -> TextStylePatch {
    let mut patch = StylePatch::default();
    for (key, value) in properties {
        apply_text_style_property(&mut patch, key, value);
    }
    patch.text_patch()
}

pub fn text_style_patch_to_properties(patch: &TextStylePatch) -> BTreeMap<String, Value> {
    let mut properties = BTreeMap::new();
    if let Some(color) = patch.color {
        properties.insert("color".to_string(), color_to_value(color));
    }
    if let Some(size) = patch.size {
        properties.insert("font_size".to_string(), Value::Float(f64::from(size)));
    }
    if let Some(line_height) = patch.line_height {
        properties.insert(
            "line_height".to_string(),
            Value::Float(f64::from(line_height)),
        );
    }
    if let Some(family) = &patch.family {
        properties.insert("font_family".to_string(), Value::Text(family.clone()));
    }
    if let Some(weight) = patch.weight {
        properties.insert("font_weight".to_string(), Value::Int(i64::from(weight)));
    }
    if let Some(style) = patch.style {
        let name = match style {
            FontStyle::Normal => "normal",
            FontStyle::Italic => "italic",
            FontStyle::Oblique => "oblique",
        };
        properties.insert("font_style".to_string(), Value::Text(name.to_string()));
    }
    if let Some(stretch) = patch.stretch {
        let name = match stretch {
            FontStretch::UltraCondensed => "ultra_condensed",
            FontStretch::ExtraCondensed => "extra_condensed",
            FontStretch::Condensed => "condensed",
            FontStretch::SemiCondensed => "semi_condensed",
            FontStretch::Normal => "normal",
            FontStretch::SemiExpanded => "semi_expanded",
            FontStretch::Expanded => "expanded",
            FontStretch::ExtraExpanded => "extra_expanded",
            FontStretch::UltraExpanded => "ultra_expanded",
        };
        properties.insert("font_stretch".to_string(), Value::Text(name.to_string()));
    }
    if let Some(features) = &patch.features {
        let mut table = BTreeMap::new();
        for feature in features {
            let tag = std::str::from_utf8(&feature.tag).expect("font feature tags are ASCII");
            table.insert(tag.to_string(), Value::Int(i64::from(feature.value)));
        }
        properties.insert("font_features".to_string(), Value::Table(table));
    }
    if let Some(variations) = &patch.variations {
        let mut table = BTreeMap::new();
        for variation in variations {
            let tag = std::str::from_utf8(&variation.tag).expect("font variation tags are ASCII");
            table.insert(tag.to_string(), Value::Float(f64::from(variation.value)));
        }
        properties.insert("font_variations".to_string(), Value::Table(table));
    }
    if let Some(decoration) = patch.decoration {
        let mut tokens = Vec::new();
        match decoration.underline {
            UnderlineStyle::None => {}
            UnderlineStyle::Single => tokens.push("underline"),
            UnderlineStyle::Double => tokens.push("double_underline"),
        }
        if decoration.strikethrough {
            tokens.push("strikethrough");
        }
        if decoration.overline {
            tokens.push("overline");
        }
        let value = if tokens.is_empty() {
            "none".to_string()
        } else {
            tokens.join(" ")
        };
        properties.insert("text_decoration".to_string(), Value::Text(value));
    }
    if let Some(color) = patch.decoration_color {
        properties.insert("text_decoration_color".to_string(), color_to_value(color));
    }
    if let Some(spacing) = patch.letter_spacing {
        properties.insert(
            "letter_spacing".to_string(),
            Value::Float(f64::from(spacing)),
        );
    }
    if let Some(spacing) = patch.word_spacing {
        properties.insert("word_spacing".to_string(), Value::Float(f64::from(spacing)));
    }
    properties
}

fn color_to_value(color: Color) -> Value {
    let [red, green, blue, alpha] = color.to_rgba8();
    Value::Text(format!("#{red:02x}{green:02x}{blue:02x}{alpha:02x}"))
}

pub(crate) fn apply_style_property(patch: &mut StylePatch, key: &str, value: &Value) {
    match key {
        "display" => {
            patch.display = Some(match parse_name_value(value) {
                "flex" => Display::Flex,
                "grid" => Display::Grid,
                "block" => Display::Block,
                "none" => Display::None,
                other => panic!("unknown display {other:?}"),
            })
        }
        "direction" => {
            patch.direction = Some(match parse_name_value(value) {
                "row" => Direction::Row,
                "column" => Direction::Column,
                other => panic!("unknown direction {other:?}"),
            })
        }
        "justify" => {
            patch.justify = Some(match parse_name_value(value) {
                "start" => Justify::Start,
                "center" => Justify::Center,
                "end" => Justify::End,
                "stretch" => Justify::Stretch,
                "space_between" => Justify::SpaceBetween,
                "space_around" => Justify::SpaceAround,
                "space_evenly" => Justify::SpaceEvenly,
                other => panic!("unknown justify {other:?}"),
            })
        }
        "align" => {
            patch.align = Some(match parse_name_value(value) {
                "start" => Align::Start,
                "center" => Align::Center,
                "end" => Align::End,
                "stretch" => Align::Stretch,
                "baseline" => Align::Baseline,
                other => panic!("unknown align {other:?}"),
            })
        }
        "align_content" => {
            patch.align_content = Some(match parse_name_value(value) {
                "start" => AlignContent::Start,
                "center" => AlignContent::Center,
                "end" => AlignContent::End,
                "stretch" => AlignContent::Stretch,
                "space_between" => AlignContent::SpaceBetween,
                "space_around" => AlignContent::SpaceAround,
                "space_evenly" => AlignContent::SpaceEvenly,
                other => panic!("unknown align_content {other:?}"),
            })
        }
        "align_self" => {
            patch.align_self = Some(match parse_name_value(value) {
                "auto" => AlignSelf::Auto,
                "start" => AlignSelf::Start,
                "center" => AlignSelf::Center,
                "end" => AlignSelf::End,
                "stretch" => AlignSelf::Stretch,
                "baseline" => AlignSelf::Baseline,
                other => panic!("unknown align_self {other:?}"),
            })
        }
        "justify_items" => {
            patch.justify_items = Some(match parse_name_value(value) {
                "start" => Align::Start,
                "center" => Align::Center,
                "end" => Align::End,
                "stretch" => Align::Stretch,
                "baseline" => Align::Baseline,
                other => panic!("unknown justify_items {other:?}"),
            })
        }
        "justify_self" => {
            patch.justify_self = Some(match parse_name_value(value) {
                "auto" => AlignSelf::Auto,
                "start" => AlignSelf::Start,
                "center" => AlignSelf::Center,
                "end" => AlignSelf::End,
                "stretch" => AlignSelf::Stretch,
                "baseline" => AlignSelf::Baseline,
                other => panic!("unknown justify_self {other:?}"),
            })
        }
        "flex_wrap" => {
            patch.flex_wrap = Some(match parse_name_value(value) {
                "nowrap" => FlexWrap::NoWrap,
                "wrap" => FlexWrap::Wrap,
                "wrap_reverse" => FlexWrap::WrapReverse,
                "balance" => FlexWrap::Balance,
                "balance_reverse" => FlexWrap::BalanceReverse,
                other => panic!("unknown flex_wrap {other:?}"),
            })
        }
        "flex_basis" => patch.flex_basis = Some(parse_dimension(value)),
        "flex_line_count" => {
            let count = value.as_int();
            assert!(
                (1..=i64::from(u16::MAX)).contains(&count),
                "flex_line_count is a positive integer"
            );
            patch.flex_line_count =
                Some(u16::try_from(count).expect("flex_line_count fits in u16"));
        }
        "box_sizing" => {
            patch.box_sizing = Some(match parse_name_value(value) {
                "border_box" => BoxSizing::BorderBox,
                "content_box" => BoxSizing::ContentBox,
                other => panic!("unknown box_sizing {other:?}"),
            })
        }
        "field_sizing" => {
            patch.field_sizing = Some(match parse_name_value(value) {
                "fixed" => FieldSizing::Fixed,
                "content" => FieldSizing::Content,
                other => panic!("unknown field_sizing {other:?}"),
            })
        }
        "float" => {
            patch.float = Some(match parse_name_value(value) {
                "none" => Float::None,
                "left" => Float::Left,
                "right" => Float::Right,
                other => panic!("unknown float {other:?}"),
            })
        }
        "clear" => {
            patch.clear = Some(match parse_name_value(value) {
                "none" => Clear::None,
                "left" => Clear::Left,
                "right" => Clear::Right,
                "both" => Clear::Both,
                other => panic!("unknown clear {other:?}"),
            })
        }
        "aspect_ratio" => {
            let ratio = parse_number(value);
            assert!(
                ratio.is_finite() && ratio > 0.0,
                "aspect_ratio is positive and finite"
            );
            patch.aspect_ratio = Some(ratio);
        }
        "gap" => {
            let gap = parse_number(value);
            assert!(
                gap.is_finite() && gap >= 0.0,
                "gap is non-negative and finite"
            );
            patch.gap = Some(gap);
        }
        "row_gap" => {
            let gap = parse_number(value);
            assert!(
                gap.is_finite() && gap >= 0.0,
                "row_gap is non-negative and finite"
            );
            patch.row_gap = Some(gap);
        }
        "column_gap" => {
            let gap = parse_number(value);
            assert!(
                gap.is_finite() && gap >= 0.0,
                "column_gap is non-negative and finite"
            );
            patch.column_gap = Some(gap);
        }
        "grid_template_columns" => {
            if let Value::Text(text) = value
                && text.trim().eq_ignore_ascii_case("subgrid")
            {
                patch.grid_subgrid_columns = Some(true);
                patch.grid_template_columns = Some(Vec::new());
            } else {
                patch.grid_subgrid_columns = Some(false);
                patch.grid_template_columns = Some(parse_grid_tracks(value, true));
            }
        }
        "grid_template_rows" => {
            if let Value::Text(text) = value
                && text.trim().eq_ignore_ascii_case("subgrid")
            {
                patch.grid_subgrid_rows = Some(true);
                patch.grid_template_rows = Some(Vec::new());
            } else {
                patch.grid_subgrid_rows = Some(false);
                patch.grid_template_rows = Some(parse_grid_tracks(value, true));
            }
        }
        "grid_auto_columns" => patch.grid_auto_columns = Some(parse_grid_tracks(value, false)),
        "grid_auto_rows" => patch.grid_auto_rows = Some(parse_grid_tracks(value, false)),
        "grid_auto_flow" => {
            patch.grid_auto_flow = Some(match parse_name_value(value) {
                "row" => GridAutoFlow::Row,
                "column" => GridAutoFlow::Column,
                "row_dense" | "row dense" => GridAutoFlow::RowDense,
                "column_dense" | "column dense" => GridAutoFlow::ColumnDense,
                other => panic!("unknown grid_auto_flow {other:?}"),
            })
        }
        "grid_template_areas" => patch.grid_template_areas = Some(parse_grid_template_areas(value)),
        "grid_column" => patch.grid_column = Some(parse_grid_axis(value)),
        "grid_row" => patch.grid_row = Some(parse_grid_axis(value)),
        "grid_area" => patch.grid_area = Some(parse_grid_area(value)),
        "width" => {
            if anchor_text(value) {
                patch.anchor_width = Some(parse_anchor_size_function(value));
            } else {
                patch.width = Some(parse_dimension(value));
            }
        }
        "height" => {
            if anchor_text(value) {
                patch.anchor_height = Some(parse_anchor_size_function(value));
            } else {
                patch.height = Some(parse_dimension(value));
            }
        }
        "min_width" => {
            if anchor_text(value) {
                patch.anchor_min_width = Some(parse_anchor_size_function(value));
            } else {
                patch.min_width = Some(parse_dimension(value));
            }
        }
        "max_width" => {
            if anchor_text(value) {
                patch.anchor_max_width = Some(parse_anchor_size_function(value));
            } else {
                patch.max_width = Some(parse_dimension(value));
            }
        }
        "min_height" => {
            if anchor_text(value) {
                patch.anchor_min_height = Some(parse_anchor_size_function(value));
            } else {
                patch.min_height = Some(parse_dimension(value));
            }
        }
        "max_height" => {
            if anchor_text(value) {
                patch.anchor_max_height = Some(parse_anchor_size_function(value));
            } else {
                patch.max_height = Some(parse_dimension(value));
            }
        }
        "padding" => patch.padding = Some(parse_edges(value)),
        "margin" => {
            let (edges, anchors) = parse_margin(value);
            patch.margin = Some(edges);
            patch.anchor_margin_top = Some(anchors[0].clone());
            patch.anchor_margin_right = Some(anchors[1].clone());
            patch.anchor_margin_bottom = Some(anchors[2].clone());
            patch.anchor_margin_left = Some(anchors[3].clone());
        }
        "border_width" => patch.border_width = Some(parse_edges(value)),
        "border_color" => patch.border_color = Some(parse_border_colors(value)),
        "border_style" => patch.border_style = Some(parse_border_styles(value)),
        "scrollbar_color" => patch.scrollbar_color = Some(parse_color(value)),
        "flex_grow" => patch.flex_grow = Some(parse_number(value)),
        "flex_shrink" => patch.flex_shrink = Some(parse_number(value)),
        "order" => {
            patch.order = Some(match value {
                Value::Int(number) => i32::try_from(*number).expect("order fits in i32"),
                other => panic!("expected an integer order, found {other:?}"),
            });
        }
        "visibility" => {
            patch.visibility = Some(match parse_name_value(value) {
                "visible" => Visibility::Visible,
                "hidden" => Visibility::Hidden,
                "collapse" => Visibility::Collapse,
                other => panic!("unknown visibility {other:?}"),
            });
        }
        "pointer_events" => {
            patch.pointer_events = Some(match parse_name_value(value) {
                "auto" => PointerEvents::Auto,
                "none" => PointerEvents::None,
                other => panic!("unknown pointer_events {other:?}"),
            });
        }
        "position" => {
            patch.position = Some(match parse_name_value(value) {
                "relative" => Position::Relative,
                "absolute" => Position::Absolute,
                "fixed" => Position::Fixed,
                "sticky" => Position::Sticky,
                other => panic!("unknown position {other:?}"),
            })
        }
        "z_index" => {
            let Value::Int(number) = value else {
                panic!("z_index is an integer, found {value:?}");
            };
            patch.z_index = Some(
                i32::try_from(*number)
                    .unwrap_or_else(|_| panic!("z_index {number} fits in 32 bits")),
            );
        }
        "anchor_name" => patch.anchor_names = Some(parse_anchor_names(value)),
        "position_anchor" => patch.position_anchor = Some(parse_position_anchor(value)),
        "position_area" => patch.position_area = Some(parse_position_area_option(value)),
        "anchor_scope" => patch.anchor_scope = Some(parse_anchor_scope(value)),
        "position_try_fallbacks" => {
            patch.position_try_fallbacks = Some(parse_position_try_fallbacks(value));
        }
        "position_try" => {
            let (order, fallbacks) = parse_position_try(value);
            if let Some(order) = order {
                patch.position_try_order = Some(order);
            }
            patch.position_try_fallbacks = Some(fallbacks);
        }
        "position_try_order" => {
            patch.position_try_order = Some(parse_position_try_order(parse_name_value(value)));
        }
        "top" => {
            if anchor_text(value) {
                patch.anchor_top = Some(parse_anchor_length(value));
            } else {
                patch.inset_top = Some(parse_dimension(value));
            }
        }
        "right" => {
            if anchor_text(value) {
                patch.anchor_right = Some(parse_anchor_length(value));
            } else {
                patch.inset_right = Some(parse_dimension(value));
            }
        }
        "bottom" => {
            if anchor_text(value) {
                patch.anchor_bottom = Some(parse_anchor_length(value));
            } else {
                patch.inset_bottom = Some(parse_dimension(value));
            }
        }
        "left" => {
            if anchor_text(value) {
                patch.anchor_left = Some(parse_anchor_length(value));
            } else {
                patch.inset_left = Some(parse_dimension(value));
            }
        }
        "translate_x" => {
            let number = parse_number(value);
            assert!(number.is_finite(), "translate_x is finite");
            patch.translate_x = Some(number);
        }
        "translate_y" => {
            let number = parse_number(value);
            assert!(number.is_finite(), "translate_y is finite");
            patch.translate_y = Some(number);
        }
        "rotate" => {
            let degrees = parse_number(value);
            assert!(degrees.is_finite(), "rotate is finite");
            patch.rotate = Some(degrees);
        }
        "scale_x" => {
            let scale = parse_number(value);
            assert!(
                scale.is_finite() && scale > 0.0,
                "scale_x is finite and positive"
            );
            patch.scale_x = Some(scale);
        }
        "scale_y" => {
            let scale = parse_number(value);
            assert!(
                scale.is_finite() && scale > 0.0,
                "scale_y is finite and positive"
            );
            patch.scale_y = Some(scale);
        }
        "skew_x" => {
            let degrees = parse_number(value);
            assert!(
                degrees.is_finite() && degrees.to_radians().tan().is_finite(),
                "skew_x is finite and avoids right angles"
            );
            patch.skew_x = Some(degrees);
        }
        "skew_y" => {
            let degrees = parse_number(value);
            assert!(
                degrees.is_finite() && degrees.to_radians().tan().is_finite(),
                "skew_y is finite and avoids right angles"
            );
            patch.skew_y = Some(degrees);
        }
        "transform_origin_x" | "transform_origin_y" => {
            let origin = parse_dimension(value);
            assert!(
                !matches!(origin, Dimension::Auto),
                "a transform origin declares a length or percentage"
            );
            if key == "transform_origin_x" {
                patch.transform_origin_x = Some(origin);
            } else {
                patch.transform_origin_y = Some(origin);
            }
        }
        "overflow" => {
            patch.overflow = Some(match parse_name_value(value) {
                "visible" => Overflow::Visible,
                "hidden" => Overflow::Hidden,
                "scroll" => Overflow::Scroll,
                other => panic!("unknown overflow {other:?}"),
            })
        }
        "scroll_snap_type" => patch.scroll_snap_type = Some(parse_scroll_snap_type(value)),
        "scroll_snap_align" => patch.scroll_snap_align = Some(parse_scroll_snap_align(value)),
        "scroll_padding" => {
            patch.scroll_padding = Some(parse_scroll_edges(value, "scroll_padding"))
        }
        "scroll_margin" => patch.scroll_margin = Some(parse_scroll_edges(value, "scroll_margin")),
        "overscroll_behavior" => {
            patch.overscroll_behavior = Some(match parse_name_value(value) {
                "auto" => OverscrollBehavior::Auto,
                "contain" => OverscrollBehavior::Contain,
                "none" => OverscrollBehavior::None,
                other => panic!("unknown overscroll_behavior {other:?}"),
            })
        }
        "background" => patch.background = Some(parse_background(value)),
        "border_gradient" => {
            patch.border_gradient = Some(parse_optional_gradient(value, "border_gradient"));
        }
        "path" => patch.path = Some(parse_path(value)),
        "clip_path" => patch.clip_path = Some(parse_clip_path(value)),
        "mask" => patch.mask = Some(parse_mask(value)),
        "mask_mode" => {
            patch.mask_mode = Some(match parse_name_value(value) {
                "alpha" => MaskMode::Alpha,
                "luminance" => MaskMode::Luminance,
                other => panic!("unknown mask mode {other:?}"),
            })
        }
        "box_shadow" => patch.shadows = Some(parse_box_shadows(value)),
        "radius" => patch.radius = Some(parse_corners(value)),
        "corner_shape" => patch.corner_shape = Some(parse_corner_shapes(value)),
        "zoom" => patch.zoom = Some(parse_zoom(value)),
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
        "filter" => patch.filter = Some(parse_filter_matrix(value)),
        "backdrop_filter" => patch.backdrop_filter = Some(parse_filter_matrix(value)),
        "focus_ring_color" => patch.focus_ring_color = Some(parse_color(value)),
        "focus_ring_width" => {
            let width = parse_number(value);
            assert!(
                width.is_finite() && width >= 0.0,
                "focus ring width is non-negative and finite"
            );
            patch.focus_ring_width = Some(width);
        }
        "focus_ring_offset" => {
            let offset = parse_number(value);
            assert!(offset.is_finite(), "focus ring offset is finite");
            patch.focus_ring_offset = Some(offset);
        }
        "blend_mode" => {
            patch.blend_mode = Some(match parse_name_value(value) {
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
        "search_highlight_color" => patch.search_highlight_color = Some(parse_color(value)),
        "search_highlight_current_color" => {
            patch.search_highlight_current_color = Some(parse_color(value));
        }
        "color" => patch.text_color = Some(parse_color(value)),
        "font_size" => patch.font_size = Some(parse_number(value)),
        "line_height" => patch.line_height = Some(parse_number(value)),
        "font_family" => patch.font_family = Some(value.as_text().to_string()),
        "font_weight" => {
            patch.font_weight = Some(value.as_int().try_into().expect("font_weight fits in u16"))
        }
        "font_style" => {
            patch.font_style = Some(match parse_name_value(value) {
                "normal" => FontStyle::Normal,
                "italic" => FontStyle::Italic,
                "oblique" => FontStyle::Oblique,
                other => panic!("unknown font style {other:?}"),
            })
        }
        "font_stretch" => patch.font_stretch = Some(parse_font_stretch(value)),
        "font_features" => patch.font_features = Some(parse_font_features(value)),
        "font_variations" => patch.font_variations = Some(parse_font_variations(value)),
        "text_decoration" => patch.text_decoration = Some(parse_text_decoration(value)),
        "text_decoration_color" => patch.text_decoration_color = Some(parse_color(value)),
        "text_align" => {
            patch.text_align = Some(match parse_name_value(value) {
                "left" => TextAlign::Left,
                "center" => TextAlign::Center,
                "right" => TextAlign::Right,
                "justify" => TextAlign::Justify,
                other => panic!("unknown text_align {other:?}"),
            })
        }
        "letter_spacing" => {
            let spacing = parse_number(value);
            assert!(spacing.is_finite(), "letter_spacing is finite");
            patch.letter_spacing = Some(spacing);
        }
        "word_spacing" => {
            let spacing = parse_number(value);
            assert!(spacing.is_finite(), "word_spacing is finite");
            patch.word_spacing = Some(spacing);
        }
        "max_lines" => {
            let lines = match value {
                Value::Int(number) => u32::try_from(*number).expect("max_lines is non-negative"),
                Value::Text(text) if text == "none" || text == "auto" => {
                    patch.max_lines = Some(None);
                    return;
                }
                other => panic!("expected max_lines integer or none, found {other:?}"),
            };
            assert!(lines > 0, "max_lines is positive");
            patch.max_lines = Some(Some(lines));
        }
        "text_overflow" => {
            patch.text_overflow = Some(match parse_name_value(value) {
                "clip" => TextOverflow::Clip,
                "ellipsis" => TextOverflow::Ellipsis,
                other => panic!("unknown text_overflow {other:?}"),
            })
        }
        "text_transform" => {
            let tokens: Vec<&str> = parse_name_value(value).split_whitespace().collect();
            patch.text_transform = Some(TextTransform::from_tokens(&tokens));
        }
        "text_indent" => patch.text_indent = Some(parse_text_indent(value)),
        "overflow_wrap" => {
            patch.overflow_wrap = Some(match parse_name_value(value) {
                "auto" => OverflowWrap::Auto,
                "normal" => OverflowWrap::Normal,
                "anywhere" => OverflowWrap::Anywhere,
                "break_word" | "break-word" => OverflowWrap::BreakWord,
                other => panic!("unknown overflow_wrap {other:?}"),
            })
        }
        "word_break" => {
            patch.word_break = Some(match parse_name_value(value) {
                "auto" => WordBreak::Auto,
                "normal" => WordBreak::Normal,
                "break_all" | "break-all" => WordBreak::BreakAll,
                "keep_all" | "keep-all" => WordBreak::KeepAll,
                other => panic!("unknown word_break {other:?}"),
            })
        }
        "line_break" => {
            patch.line_break = Some(match parse_name_value(value) {
                "auto" => LineBreak::Auto,
                "loose" => LineBreak::Loose,
                "normal" => LineBreak::Normal,
                "strict" => LineBreak::Strict,
                "anywhere" => LineBreak::Anywhere,
                other => panic!("unknown line_break {other:?}"),
            })
        }
        "text_direction" => {
            patch.text_direction = Some(match parse_name_value(value) {
                "auto" => TextDirection::Auto,
                "ltr" => TextDirection::Ltr,
                "rtl" => TextDirection::Rtl,
                other => panic!("unknown text_direction {other:?}"),
            })
        }
        "wrap" => {
            patch.wrap = Some(match parse_name_value(value) {
                "none" => TextWrap::None,
                "word" => TextWrap::Word,
                "glyph" => TextWrap::Glyph,
                "word_or_glyph" => TextWrap::WordOrGlyph,
                "balance" => TextWrap::Balance,
                "pretty" => TextWrap::Pretty,
                other => panic!("unknown wrap {other:?}"),
            })
        }
        "pointer" => patch.pointer = Some(value.as_bool()),
        "cursor" => patch.cursor = Some(CursorStyle::parse(parse_name_value(value))),
        "cursor_image" => patch.cursor_image = Some(parse_cursor_image(value)),
        "cursor_hotspot_x" => patch.cursor_hotspot_x = Some(parse_cursor_hotspot(value)),
        "cursor_hotspot_y" => patch.cursor_hotspot_y = Some(parse_cursor_hotspot(value)),
        "view_transition_name" => {
            let name = match value {
                Value::Null => None,
                Value::Text(text) => {
                    let trimmed = text.trim();
                    if trimmed.eq_ignore_ascii_case("none") || trimmed.is_empty() {
                        None
                    } else {
                        assert!(
                            trimmed.chars().all(|character| {
                                character.is_ascii_alphanumeric() || matches!(character, '-' | '_')
                            }),
                            "view_transition_name is an identifier, found {trimmed:?}"
                        );
                        Some(trimmed.to_string())
                    }
                }
                other => panic!("view_transition_name is a string or none, found {other:?}"),
            };
            patch.view_transition_name = Some(name);
        }
        other => panic!("unknown style property {other:?}"),
    }
}

fn parse_cursor_image(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::Text(text) if text == "none" => None,
        Value::Text(text) => {
            assert!(
                !text.is_empty(),
                "a cursor image names a non-empty image resource"
            );
            Some(text.clone())
        }
        other => panic!("expected a cursor image name or none, found {other:?}"),
    }
}

fn parse_cursor_hotspot(value: &Value) -> u16 {
    match value {
        Value::Int(value) => u16::try_from(*value)
            .unwrap_or_else(|_| panic!("cursor hotspot coordinates fit in 16 bits, found {value}")),
        other => panic!("expected an integer cursor hotspot, found {other:?}"),
    }
}

fn parse_scroll_snap_type(value: &Value) -> ScrollSnapType {
    let text = value.as_text();
    let mut tokens = text.split_whitespace();
    let axis = match tokens.next().expect("scroll_snap_type names an axis") {
        "none" => ScrollSnapAxis::None,
        "x" | "inline" => ScrollSnapAxis::X,
        "y" | "block" => ScrollSnapAxis::Y,
        "both" => ScrollSnapAxis::Both,
        other => panic!("unknown scroll_snap_type axis {other:?}"),
    };
    let strictness = match tokens.next() {
        Some("mandatory") => ScrollSnapStrictness::Mandatory,
        Some("proximity") => ScrollSnapStrictness::Proximity,
        Some(other) => panic!("unknown scroll_snap_type strictness {other:?}"),
        None => ScrollSnapStrictness::Proximity,
    };
    assert!(
        tokens.next().is_none(),
        "scroll_snap_type carries at most one strictness keyword"
    );
    if axis == ScrollSnapAxis::None {
        assert_eq!(
            strictness,
            ScrollSnapStrictness::Proximity,
            "scroll_snap_type none does not take a strictness"
        );
    }
    ScrollSnapType { axis, strictness }
}

fn parse_snap_align(token: &str) -> SnapAlign {
    match token {
        "none" => SnapAlign::None,
        "start" => SnapAlign::Start,
        "center" => SnapAlign::Center,
        "end" => SnapAlign::End,
        other => panic!("unknown scroll_snap_align {other:?}"),
    }
}

fn parse_scroll_snap_align(value: &Value) -> ScrollSnapAlign {
    let text = value.as_text();
    let tokens: Vec<&str> = text.split_whitespace().collect();
    match tokens.as_slice() {
        [block] => {
            let align = parse_snap_align(block);
            ScrollSnapAlign { x: align, y: align }
        }
        [block, inline] => ScrollSnapAlign {
            y: parse_snap_align(block),
            x: parse_snap_align(inline),
        },
        _ => panic!("scroll_snap_align takes one or two alignment keywords"),
    }
}

fn parse_scroll_edges(value: &Value, property: &str) -> Edges {
    let edges = parse_edges(value);
    for edge in [edges.top, edges.right, edges.bottom, edges.left] {
        assert!(
            edge.is_finite() && edge >= 0.0,
            "{property} edges are non-negative and finite"
        );
    }
    edges
}

fn parse_font_stretch(value: &Value) -> FontStretch {
    match value {
        Value::Int(_) | Value::Float(_) => FontStretch::from_percent(parse_number(value)),
        Value::Text(text) => match text.as_str() {
            "ultra_condensed" => FontStretch::UltraCondensed,
            "extra_condensed" => FontStretch::ExtraCondensed,
            "condensed" => FontStretch::Condensed,
            "semi_condensed" => FontStretch::SemiCondensed,
            "normal" => FontStretch::Normal,
            "semi_expanded" => FontStretch::SemiExpanded,
            "expanded" => FontStretch::Expanded,
            "extra_expanded" => FontStretch::ExtraExpanded,
            "ultra_expanded" => FontStretch::UltraExpanded,
            other => {
                if let Some(number) = other.strip_suffix('%') {
                    FontStretch::from_percent(
                        number
                            .parse()
                            .expect("a font stretch percentage is a number"),
                    )
                } else {
                    panic!("unknown font stretch {other:?}");
                }
            }
        },
        other => panic!("expected a font stretch, found {other:?}"),
    }
}

fn parse_tag(tag: &str) -> [u8; 4] {
    let bytes = tag.as_bytes();
    assert!(
        bytes.len() == 4 && bytes.iter().all(u8::is_ascii_graphic),
        "an OpenType tag has four printable ASCII characters: {tag:?}"
    );
    [bytes[0], bytes[1], bytes[2], bytes[3]]
}

fn parse_font_features(value: &Value) -> Vec<FontFeature> {
    let mut features: Vec<FontFeature> = value
        .as_table()
        .iter()
        .map(|(tag, value)| {
            let tag = parse_tag(tag);
            let value = match value {
                Value::Bool(flag) => u32::from(*flag),
                Value::Int(number) => {
                    u32::try_from(*number).expect("a font feature value fits in u32")
                }
                other => {
                    panic!("a font feature value is a bool or unsigned integer, found {other:?}")
                }
            };
            FontFeature { tag, value }
        })
        .collect();
    features.sort_by_key(|feature| feature.tag);
    features
}

fn parse_font_variations(value: &Value) -> Vec<FontVariation> {
    let mut variations: Vec<FontVariation> = value
        .as_table()
        .iter()
        .map(|(tag, value)| {
            let tag = parse_tag(tag);
            FontVariation {
                tag,
                value: parse_number(value),
            }
        })
        .collect();
    variations.sort_by_key(|variation| variation.tag);
    variations
}

fn parse_text_decoration(value: &Value) -> TextDecoration {
    let text = parse_name_value(value);
    if text == "none" {
        return TextDecoration::default();
    }
    let mut decoration = TextDecoration::default();
    for token in text
        .split(|character: char| character.is_whitespace() || character == '|')
        .filter(|token| !token.is_empty())
    {
        match token {
            "none" => panic!("text_decoration none cannot combine with other decorations"),
            "underline" => decoration.underline = UnderlineStyle::Single,
            "double_underline" => decoration.underline = UnderlineStyle::Double,
            "strikethrough" | "line_through" => decoration.strikethrough = true,
            "overline" => decoration.overline = true,
            other => panic!("unknown text decoration {other:?}"),
        }
    }
    assert!(
        decoration != TextDecoration::default(),
        "text_decoration declares at least one decoration"
    );
    decoration
}

fn parse_role(name: &str) -> Role {
    match name {
        "generic" | "generic_container" => Role::Generic,
        "group" => Role::Group,
        "application" => Role::Application,
        "window" => Role::Window,
        "dialog" => Role::Dialog,
        "alert_dialog" => Role::AlertDialog,
        "alert" => Role::Alert,
        "status" => Role::Status,
        "tooltip" => Role::Tooltip,
        "button" => Role::Button,
        "label" => Role::Label,
        "paragraph" => Role::Paragraph,
        "heading" => Role::Heading,
        "image" => Role::Image,
        "link" => Role::Link,
        "text_input" => Role::TextInput,
        "multiline_text_input" => Role::MultilineTextInput,
        "search_input" => Role::SearchInput,
        "password_input" => Role::PasswordInput,
        "list" => Role::List,
        "list_item" => Role::ListItem,
        "checkbox" | "check_box" => Role::Checkbox,
        "radio" | "radio_button" => Role::Radio,
        "radio_group" => Role::RadioGroup,
        "switch" => Role::Switch,
        "slider" => Role::Slider,
        "spin_button" => Role::SpinButton,
        "progress" | "progress_indicator" => Role::Progress,
        "meter" => Role::Meter,
        "menu" => Role::Menu,
        "menu_item" => Role::MenuItem,
        "menu_bar" => Role::MenuBar,
        "tab" => Role::Tab,
        "tab_list" => Role::TabList,
        "tab_panel" => Role::TabPanel,
        "toolbar" => Role::Toolbar,
        "navigation" => Role::Navigation,
        "form" => Role::Form,
        "scroll_view" => Role::ScrollView,
        "table" => Role::Table,
        "row" => Role::Row,
        "cell" => Role::Cell,
        "column_header" | "columnheader" => Role::ColumnHeader,
        "row_header" | "rowheader" => Role::RowHeader,
        "tree" => Role::Tree,
        "tree_item" => Role::TreeItem,
        "combo_box" => Role::ComboBox,
        "select" => Role::Select,
        "date_input" => Role::DateInput,
        "time_input" => Role::TimeInput,
        "date_time_input" | "datetime_input" => Role::DateTimeInput,
        "list_box" => Role::ListBox,
        "option" => Role::Option,
        "log" => Role::Log,
        "timer" => Role::Timer,
        other => panic!("unknown role {other:?}"),
    }
}

fn parse_step_position(name: &str) -> StepPosition {
    match name.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "jump_start" | "start" => StepPosition::JumpStart,
        "jump_end" | "end" => StepPosition::JumpEnd,
        "jump_none" => StepPosition::JumpNone,
        "jump_both" => StepPosition::JumpBoth,
        other => panic!("unknown step easing position {other:?}"),
    }
}

fn cubic_bezier_easing(x1: f32, y1: f32, x2: f32, y2: f32) -> Easing {
    assert!(
        x1.is_finite() && y1.is_finite() && x2.is_finite() && y2.is_finite(),
        "cubic bezier control points are finite"
    );
    assert!(
        (0.0..=1.0).contains(&x1) && (0.0..=1.0).contains(&x2),
        "cubic bezier x control points lie between zero and one"
    );
    Easing::CubicBezier { x1, y1, x2, y2 }
}

fn step_easing(count: NonZeroU32, position: StepPosition) -> Easing {
    assert!(
        position != StepPosition::JumpNone || count.get() > 1,
        "jump_none step easing has at least two steps"
    );
    Easing::Steps { count, position }
}

fn parse_easing(value: &Toml) -> Easing {
    match value {
        Toml::String(text) => parse_easing_text(text),
        Toml::Table(table) => parse_easing_table(table),
        other => panic!("an easing is a name, function call or table, found {other:?}"),
    }
}

fn parse_easing_text(text: &str) -> Easing {
    let lower = text.trim().to_ascii_lowercase();
    if let Some(rest) = lower
        .strip_prefix("cubic_bezier(")
        .or_else(|| lower.strip_prefix("cubic-bezier("))
    {
        let arguments = rest
            .strip_suffix(')')
            .unwrap_or_else(|| panic!("cubic bezier easing closes with a parenthesis: {text:?}"));
        let numbers = arguments
            .split(',')
            .map(|part| {
                part.trim().parse::<f32>().unwrap_or_else(|_| {
                    panic!("cubic bezier argument {:?} is a number", part.trim())
                })
            })
            .collect::<Vec<_>>();
        assert_eq!(
            numbers.len(),
            4,
            "cubic bezier easing takes four control coordinates"
        );
        return cubic_bezier_easing(numbers[0], numbers[1], numbers[2], numbers[3]);
    }
    if let Some(rest) = lower.strip_prefix("steps(") {
        let arguments = rest
            .strip_suffix(')')
            .unwrap_or_else(|| panic!("steps easing closes with a parenthesis: {text:?}"));
        let mut parts = arguments.split(',');
        let count_text = parts
            .next()
            .expect("steps easing declares a step count")
            .trim();
        let count = count_text
            .parse::<u32>()
            .unwrap_or_else(|_| panic!("steps easing count {count_text:?} is a positive integer"));
        let count = NonZeroU32::new(count).expect("steps easing count is positive");
        let position = match parts.next().map(str::trim) {
            Some(name) => parse_step_position(name),
            None => StepPosition::JumpEnd,
        };
        assert!(
            parts.next().is_none(),
            "steps easing takes a count and optional jump position"
        );
        return step_easing(count, position);
    }
    match lower.replace('-', "_").as_str() {
        "linear" => Easing::Linear,
        "ease_in" => Easing::EaseIn,
        "ease_out" => Easing::EaseOut,
        "ease_in_out" => Easing::EaseInOut,
        other => panic!("unknown easing {other:?}"),
    }
}

fn parse_easing_table(table: &Table) -> Easing {
    if let Some(value) = table.get("cubic_bezier") {
        for key in table.keys() {
            assert!(
                matches!(key.as_str(), "cubic_bezier"),
                "unknown cubic bezier easing property {key:?}"
            );
        }
        let Toml::Array(items) = value else {
            panic!("cubic_bezier easing is an array of four control coordinates");
        };
        assert_eq!(
            items.len(),
            4,
            "cubic bezier easing takes four control coordinates"
        );
        let coordinate = |value: &Toml| match value {
            Toml::Integer(number) => *number as f32,
            Toml::Float(number) => *number as f32,
            other => panic!("cubic bezier coordinate is numeric, found {other:?}"),
        };
        return cubic_bezier_easing(
            coordinate(&items[0]),
            coordinate(&items[1]),
            coordinate(&items[2]),
            coordinate(&items[3]),
        );
    }
    if let Some(value) = table.get("steps") {
        for key in table.keys() {
            assert!(
                matches!(key.as_str(), "steps" | "position"),
                "unknown steps easing property {key:?}"
            );
        }
        let Toml::Integer(count) = value else {
            panic!("steps easing count is an integer, found {value:?}");
        };
        let count = u32::try_from(*count).expect("steps easing count is non-negative");
        let count = NonZeroU32::new(count).expect("steps easing count is positive");
        let position = match table.get("position") {
            Some(Toml::String(name)) => parse_step_position(name),
            Some(other) => panic!("step easing position is a string, found {other:?}"),
            None => StepPosition::JumpEnd,
        };
        return step_easing(count, position);
    }
    panic!("an easing table declares cubic_bezier or steps");
}

fn parse_animations(table: &Table) -> HashMap<String, Animation> {
    let mut animations = HashMap::new();
    for name in table.keys() {
        let mut stack = Vec::new();
        let animation = parse_animation(name, table, &mut stack);
        animations.insert(name.clone(), animation);
    }
    animations
}

fn parse_animation(name: &str, table: &Table, stack: &mut Vec<String>) -> Animation {
    assert!(
        !stack.iter().any(|entry| entry == name),
        "the animation group {name:?} recursively references itself"
    );
    let raw = table
        .get(name)
        .unwrap_or_else(|| panic!("the animation {name:?} is defined"))
        .as_table()
        .unwrap_or_else(|| panic!("the animation {name:?} is a table"));
    if raw.contains_key("children") {
        for key in raw.keys() {
            assert!(
                matches!(
                    key.as_str(),
                    "children" | "delay_ms" | "stagger_ms" | "iterations" | "direction" | "fill"
                ),
                "unknown animation group property {key:?}"
            );
        }
        let delay_ms = parse_optional_number(raw, "delay_ms", 0.0);
        let stagger_ms = parse_optional_number(raw, "stagger_ms", 0.0);
        let iterations = parse_animation_iterations(raw);
        let direction = parse_animation_direction(raw);
        let fill = parse_animation_fill(raw);
        assert!(
            delay_ms.is_finite() && delay_ms >= 0.0,
            "animation delay is non-negative and finite"
        );
        assert!(
            stagger_ms.is_finite() && stagger_ms >= 0.0,
            "animation stagger is non-negative and finite"
        );
        let Toml::Array(items) = raw
            .get("children")
            .expect("the animation group declares children")
        else {
            panic!("animation group children is an array of names");
        };
        assert!(
            !items.is_empty(),
            "an animation group contains at least one child"
        );
        stack.push(name.to_string());
        let children = items
            .iter()
            .map(|item| {
                let child = item
                    .as_str()
                    .expect("an animation child is an animation name");
                parse_animation(child, table, stack)
            })
            .collect::<Vec<_>>();
        stack.pop();
        for child in &children {
            assert!(
                child.is_time_based(),
                "animation group children are time-based animations"
            );
            assert!(
                child.total_duration_ms().is_some(),
                "animation group children are finite animations"
            );
        }
        return Animation::Group(AnimationGroup {
            delay_ms,
            stagger_ms,
            children,
            iterations,
            direction,
            fill,
        });
    }
    for key in raw.keys() {
        assert!(
            matches!(
                key.as_str(),
                "duration_ms"
                    | "delay_ms"
                    | "easing"
                    | "keyframes"
                    | "timeline"
                    | "iterations"
                    | "direction"
                    | "fill"
            ),
            "unknown animation property {key:?}"
        );
    }
    let timeline = match raw.get("timeline") {
        Some(value) => parse_timeline(value),
        None => AnimationTimeline::Time,
    };
    let driven = !timeline.is_time();
    if driven {
        assert!(
            !raw.contains_key("duration_ms")
                && !raw.contains_key("delay_ms")
                && !raw.contains_key("iterations")
                && !raw.contains_key("direction")
                && !raw.contains_key("fill"),
            "a timeline-driven animation does not declare duration_ms, delay_ms, iterations, direction or fill"
        );
    }
    let iterations = parse_animation_iterations(raw);
    let direction = parse_animation_direction(raw);
    let fill = parse_animation_fill(raw);
    let duration_ms = if driven {
        1.0
    } else {
        let duration_ms = parse_optional_number(raw, "duration_ms", 0.0);
        assert!(
            duration_ms.is_finite() && duration_ms > 0.0,
            "animation duration is positive and finite"
        );
        duration_ms
    };
    let delay_ms = if driven {
        0.0
    } else {
        let delay_ms = parse_optional_number(raw, "delay_ms", 0.0);
        assert!(
            delay_ms.is_finite() && delay_ms >= 0.0,
            "animation delay is non-negative and finite"
        );
        delay_ms
    };
    let easing = match raw.get("easing") {
        Some(value) => parse_easing(value),
        None => Easing::Linear,
    };
    let Toml::Array(items) = raw
        .get("keyframes")
        .expect("the animation track declares keyframes")
    else {
        panic!("animation keyframes is an array of tables");
    };
    assert!(
        !items.is_empty(),
        "an animation track contains at least one keyframe"
    );
    let keyframes: Vec<Keyframe> = items
        .iter()
        .map(|item| {
            let keyframe = item.as_table().expect("a keyframe is a table");
            let at = parse_optional_number(keyframe, "at", 0.0);
            assert!(
                at.is_finite() && (0.0..=1.0).contains(&at),
                "keyframe offset lies between zero and one"
            );
            let easing = keyframe.get("easing").map(parse_easing);
            let mut patch = StylePatch::default();
            for (key, value) in keyframe {
                if matches!(key.as_str(), "at" | "easing") {
                    continue;
                }
                assert!(
                    matches!(
                        key.as_str(),
                        "background"
                            | "border_gradient"
                            | "path"
                            | "clip_path"
                            | "mask"
                            | "mask_mode"
                            | "border_color"
                            | "border_style"
                            | "radius"
                            | "corner_shape"
                            | "zoom"
                            | "color"
                            | "opacity"
                            | "blur"
                            | "translate_x"
                            | "translate_y"
                            | "rotate"
                            | "scale_x"
                            | "scale_y"
                            | "skew_x"
                            | "skew_y"
                            | "box_shadow"
                            | "filter"
                            | "backdrop_blur"
                            | "backdrop_filter"
                    ),
                    "keyframe property {key:?} is not animatable"
                );
                apply_style_property(&mut patch, key, &Value::from_toml(value.clone()));
            }
            let style = VisualStylePatch::from_style_patch(&patch);
            assert!(
                !style.is_empty(),
                "a keyframe declares at least one animatable property"
            );
            Keyframe { at, style, easing }
        })
        .collect();
    for pair in keyframes.windows(2) {
        assert!(
            pair[0].at < pair[1].at,
            "keyframe offsets strictly increase"
        );
    }
    assert_eq!(
        keyframes.first().expect("keyframes are non-empty").at,
        0.0,
        "a keyframe track starts at offset zero"
    );
    assert_eq!(
        keyframes.last().expect("keyframes are non-empty").at,
        1.0,
        "a keyframe track ends at offset one"
    );
    Animation::Track(KeyframeTrack {
        duration_ms,
        delay_ms,
        easing,
        keyframes,
        timeline,
        iterations,
        direction,
        fill,
    })
}

fn parse_animation_iterations(raw: &Table) -> AnimationIterations {
    match raw.get("iterations") {
        None => AnimationIterations::ONCE,
        Some(Toml::String(text)) => {
            assert_eq!(
                text, "infinite",
                "animation iterations is a positive integer or \"infinite\""
            );
            AnimationIterations::Infinite
        }
        Some(Toml::Integer(count)) => {
            let count = u32::try_from(*count).expect("animation iterations is non-negative");
            let count = NonZeroU32::new(count).expect("animation iterations is positive");
            AnimationIterations::Count(count)
        }
        Some(other) => {
            panic!("animation iterations is a positive integer or \"infinite\", found {other:?}")
        }
    }
}

fn parse_animation_direction(raw: &Table) -> AnimationDirection {
    match raw.get("direction") {
        None => AnimationDirection::Normal,
        Some(value) => {
            AnimationDirection::parse(value.as_str().expect("animation direction is a string"))
        }
    }
}

fn parse_animation_fill(raw: &Table) -> AnimationFill {
    match raw.get("fill") {
        None => AnimationFill::Both,
        Some(value) => AnimationFill::parse(value.as_str().expect("animation fill is a string")),
    }
}

fn parse_timeline(value: &Toml) -> AnimationTimeline {
    let name = match value {
        Toml::String(name) => name.as_str(),
        Toml::Table(table) => {
            for key in table.keys() {
                assert!(
                    matches!(key.as_str(), "kind" | "container" | "axis" | "range"),
                    "unknown timeline property {key:?}"
                );
            }
            let kind = table
                .get("kind")
                .expect("a timeline table declares its kind")
                .as_str()
                .expect("a timeline kind is a string");
            if kind == "time" {
                assert!(table.len() == 1, "a time timeline declares only its kind");
                return AnimationTimeline::Time;
            }
            let container = table.get("container").map(|value| {
                let name = value
                    .as_str()
                    .expect("a timeline container names a node")
                    .to_string();
                assert!(!name.is_empty(), "a timeline container name is non-empty");
                name
            });
            let axis = match table.get("axis") {
                Some(value) => {
                    TimelineAxis::parse(value.as_str().expect("a timeline axis is a string"))
                }
                None => TimelineAxis::Vertical,
            };
            let range = match table.get("range") {
                Some(value) => {
                    let Toml::Array(items) = value else {
                        panic!("a timeline range is an [start, end] pair");
                    };
                    assert_eq!(items.len(), 2, "a timeline range declares two numbers");
                    let start = timeline_number(&items[0]);
                    let end = timeline_number(&items[1]);
                    TimelineRange::new(start, end)
                }
                None => TimelineRange::default(),
            };
            return match kind {
                "scroll" => AnimationTimeline::Scroll {
                    container,
                    axis,
                    range,
                },
                "view" => AnimationTimeline::View {
                    container,
                    axis,
                    range,
                },
                other => panic!("unknown timeline kind {other:?}"),
            };
        }
        other => panic!("a timeline is a kind name or a table, found {other:?}"),
    };
    match name {
        "time" => AnimationTimeline::Time,
        "scroll" => AnimationTimeline::Scroll {
            container: None,
            axis: TimelineAxis::Vertical,
            range: TimelineRange::default(),
        },
        "view" => AnimationTimeline::View {
            container: None,
            axis: TimelineAxis::Vertical,
            range: TimelineRange::default(),
        },
        other => panic!("unknown timeline {other:?}"),
    }
}

fn timeline_number(value: &Toml) -> f32 {
    match value {
        Toml::Integer(number) => *number as f32,
        Toml::Float(number) => *number as f32,
        other => panic!("a timeline number is numeric, found {other:?}"),
    }
}

fn parse_path(value: &Value) -> Option<PathData> {
    let text = value.as_text().trim();
    if text.is_empty() || text == "none" {
        return None;
    }
    Some(PathData::parse(text))
}

fn parse_clip_path(value: &Value) -> Option<ClipPath> {
    match value {
        Value::Null => None,
        Value::Text(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() || trimmed == "none" {
                None
            } else {
                Some(ClipPath::parse(trimmed))
            }
        }
        other => panic!("clip_path is a basic shape function, path data or none, found {other:?}"),
    }
}

fn parse_corner_shapes(value: &Value) -> CornerShapes {
    let parse_value = |value: &Value| match value {
        Value::Text(text) => CornerShape::parse(text),
        other => panic!("a corner shape is a keyword or superellipse(), found {other:?}"),
    };
    let from_tokens = |tokens: Vec<CornerShape>| -> CornerShapes {
        match tokens.as_slice() {
            [all] => CornerShapes::all(*all),
            [first, second] => CornerShapes {
                top_left: *first,
                top_right: *second,
                bottom_right: *first,
                bottom_left: *second,
            },
            [first, second, third] => CornerShapes {
                top_left: *first,
                top_right: *second,
                bottom_right: *third,
                bottom_left: *second,
            },
            [top_left, top_right, bottom_right, bottom_left] => CornerShapes {
                top_left: *top_left,
                top_right: *top_right,
                bottom_right: *bottom_right,
                bottom_left: *bottom_left,
            },
            other => panic!(
                "corner_shape declares one to four values, found {}",
                other.len()
            ),
        }
    };
    match value {
        Value::Text(text) => {
            let tokens = split_shape_tokens(text)
                .into_iter()
                .map(CornerShape::parse)
                .collect();
            from_tokens(tokens)
        }
        Value::List(items) => {
            let tokens: Vec<CornerShape> = items.iter().map(parse_value).collect();
            from_tokens(tokens)
        }
        Value::Table(table) => {
            for key in table.keys() {
                assert!(
                    matches!(
                        key.as_str(),
                        "top_left" | "top_right" | "bottom_right" | "bottom_left"
                    ),
                    "unknown corner_shape property {key:?}"
                );
            }
            let corner = |key: &str| table.get(key).map_or(CornerShape::ROUND, parse_value);
            CornerShapes {
                top_left: corner("top_left"),
                top_right: corner("top_right"),
                bottom_right: corner("bottom_right"),
                bottom_left: corner("bottom_left"),
            }
        }
        other => panic!("corner_shape is a value list, table or string, found {other:?}"),
    }
}

fn split_shape_tokens(text: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut depth = 0usize;
    let mut start = None;
    for (index, character) in text.char_indices() {
        match character {
            '(' => {
                depth += 1;
                start.get_or_insert(index);
            }
            ')' => {
                depth = depth
                    .checked_sub(1)
                    .expect("corner_shape parentheses balance");
                start.get_or_insert(index);
            }
            c if c.is_whitespace() && depth == 0 => {
                if let Some(begin) = start.take() {
                    tokens.push(text[begin..index].trim());
                }
            }
            _ => {
                start.get_or_insert(index);
            }
        }
    }
    assert_eq!(depth, 0, "corner_shape parentheses balance: {text:?}");
    if let Some(begin) = start {
        tokens.push(text[begin..].trim());
    }
    tokens
        .into_iter()
        .filter(|token| !token.is_empty())
        .collect()
}

fn parse_zoom(value: &Value) -> f32 {
    let zoom = match value {
        Value::Int(number) => *number as f32,
        Value::Float(number) => *number as f32,
        Value::Text(text) => {
            let trimmed = text.trim();
            if trimmed == "normal" {
                1.0
            } else if let Some(number) = trimmed.strip_suffix('%') {
                number
                    .parse::<f32>()
                    .unwrap_or_else(|_| panic!("invalid zoom percentage {trimmed:?}"))
                    / 100.0
            } else {
                trimmed
                    .parse::<f32>()
                    .unwrap_or_else(|_| panic!("invalid zoom factor {trimmed:?}"))
            }
        }
        other => panic!("zoom is a number, percentage or normal, found {other:?}"),
    };
    assert!(
        zoom.is_finite() && zoom >= 0.0,
        "a zoom factor is non-negative and finite"
    );
    if zoom == 0.0 { 1.0 } else { zoom }
}

fn parse_filter_matrix(value: &Value) -> FilterMatrix {
    let text = value.as_text();
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed == "none" {
        return FilterMatrix::IDENTITY;
    }
    let mut matrix = FilterMatrix::IDENTITY;
    let bytes = trimmed.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        while index < bytes.len() && (bytes[index].is_ascii_whitespace() || bytes[index] == b',') {
            index += 1;
        }
        if index == bytes.len() {
            break;
        }
        let name_start = index;
        while index < bytes.len() && bytes[index] != b'(' {
            index += 1;
        }
        assert!(
            index < bytes.len(),
            "a filter function carries a parenthesis"
        );
        let name = trimmed[name_start..index].trim();
        index += 1;
        let argument_start = index;
        while index < bytes.len() && bytes[index] != b')' {
            index += 1;
        }
        assert!(
            index < bytes.len(),
            "a filter function closes its parenthesis"
        );
        let argument = trimmed[argument_start..index].trim();
        index += 1;
        matrix = matrix.then(filter_function_matrix(name, argument));
    }
    matrix
}

fn filter_function_matrix(name: &str, argument: &str) -> FilterMatrix {
    let amount = filter_amount(argument);
    match name {
        "brightness" => FilterMatrix::from_rows([
            [amount, 0.0, 0.0, 0.0],
            [0.0, amount, 0.0, 0.0],
            [0.0, 0.0, amount, 0.0],
        ]),
        "contrast" => {
            let bias = 0.5 - 0.5 * amount;
            FilterMatrix::from_rows([
                [amount, 0.0, 0.0, bias],
                [0.0, amount, 0.0, bias],
                [0.0, 0.0, amount, bias],
            ])
        }
        "saturate" => saturate_matrix(amount),
        "grayscale" => {
            let factor = amount.clamp(0.0, 1.0);
            let gray = saturate_matrix(0.0);
            let rows = [
                lerp_row(FilterMatrix::IDENTITY.rows()[0], gray.rows()[0], factor),
                lerp_row(FilterMatrix::IDENTITY.rows()[1], gray.rows()[1], factor),
                lerp_row(FilterMatrix::IDENTITY.rows()[2], gray.rows()[2], factor),
            ];
            FilterMatrix::from_rows(rows)
        }
        "sepia" => {
            let factor = 1.0 - amount.clamp(0.0, 1.0);
            FilterMatrix::from_rows([
                [
                    0.393 + 0.607 * factor,
                    0.769 - 0.769 * factor,
                    0.189 - 0.189 * factor,
                    0.0,
                ],
                [
                    0.349 - 0.349 * factor,
                    0.686 + 0.314 * factor,
                    0.168 - 0.168 * factor,
                    0.0,
                ],
                [
                    0.272 - 0.272 * factor,
                    0.534 - 0.534 * factor,
                    0.131 + 0.869 * factor,
                    0.0,
                ],
            ])
        }
        "invert" => {
            let factor = amount.clamp(0.0, 1.0);
            let scale = 1.0 - 2.0 * factor;
            FilterMatrix::from_rows([
                [scale, 0.0, 0.0, factor],
                [0.0, scale, 0.0, factor],
                [0.0, 0.0, scale, factor],
            ])
        }
        "hue_rotate" => hue_rotate_matrix(argument),
        "blur" => panic!("use the blur property for blur filters"),
        other => panic!("unknown filter function {other:?}"),
    }
}

fn lerp_row(start: [f32; 4], end: [f32; 4], t: f32) -> [f32; 4] {
    [
        start[0] + (end[0] - start[0]) * t,
        start[1] + (end[1] - start[1]) * t,
        start[2] + (end[2] - start[2]) * t,
        start[3] + (end[3] - start[3]) * t,
    ]
}

fn saturate_matrix(amount: f32) -> FilterMatrix {
    FilterMatrix::from_rows([
        [
            0.213 + 0.787 * amount,
            0.715 - 0.715 * amount,
            0.072 - 0.072 * amount,
            0.0,
        ],
        [
            0.213 - 0.213 * amount,
            0.715 + 0.285 * amount,
            0.072 - 0.072 * amount,
            0.0,
        ],
        [
            0.213 - 0.213 * amount,
            0.715 - 0.715 * amount,
            0.072 + 0.928 * amount,
            0.0,
        ],
    ])
}

fn hue_rotate_matrix(argument: &str) -> FilterMatrix {
    let degrees = filter_degrees(argument);
    let radians = degrees.to_radians();
    let cos = radians.cos();
    let sin = radians.sin();
    FilterMatrix::from_rows([
        [
            0.213 + cos * 0.787 - sin * 0.213,
            0.715 - cos * 0.715 - sin * 0.715,
            0.072 - cos * 0.072 + sin * 0.928,
            0.0,
        ],
        [
            0.213 - cos * 0.213 + sin * 0.143,
            0.715 + cos * 0.285 + sin * 0.140,
            0.072 - cos * 0.072 - sin * 0.283,
            0.0,
        ],
        [
            0.213 - cos * 0.213 - sin * 0.787,
            0.715 - cos * 0.715 + sin * 0.715,
            0.072 + cos * 0.928 + sin * 0.072,
            0.0,
        ],
    ])
}

fn filter_amount(argument: &str) -> f32 {
    let trimmed = argument.trim();
    let (number, percent) = match trimmed.strip_suffix('%') {
        Some(number) => (number, true),
        None => (trimmed, false),
    };
    let value: f32 = number
        .parse()
        .unwrap_or_else(|_| panic!("filter amount {argument:?} is a number"));
    let value = if percent { value / 100.0 } else { value };
    assert!(
        value.is_finite() && value >= 0.0,
        "filter amount is non-negative and finite"
    );
    value
}

fn filter_degrees(argument: &str) -> f32 {
    let trimmed = argument.trim();
    let value = if let Some(number) = trimmed.strip_suffix("deg") {
        number
            .parse::<f32>()
            .unwrap_or_else(|_| panic!("hue rotation {argument:?} is an angle"))
    } else {
        trimmed
            .parse::<f32>()
            .unwrap_or_else(|_| panic!("hue rotation {argument:?} is an angle"))
    };
    assert!(value.is_finite(), "hue rotation is finite");
    value
}

fn parse_view_transition(table: &Table) -> ViewTransitionSpec {
    for key in table.keys() {
        assert!(
            matches!(key.as_str(), "duration_ms" | "easing"),
            "unknown view_transition property {key:?}"
        );
    }
    let duration_ms = table.get("duration_ms").map_or(250.0, |value| {
        parse_number(&Value::from_toml(value.clone()))
    });
    let easing = match table.get("easing") {
        Some(value) => parse_easing(value),
        None => Easing::EaseInOut,
    };
    ViewTransitionSpec::new(duration_ms, easing)
}

fn parse_optional_number(table: &Table, key: &str, default: f32) -> f32 {
    table.get(key).map_or(default, |value| {
        parse_number(&Value::from_toml(value.clone()))
    })
}

fn parse_transition(table: &Table) -> (Transition, bool) {
    for key in table.keys() {
        assert!(
            matches!(
                key.as_str(),
                "delay_ms"
                    | "duration_ms"
                    | "easing"
                    | "stiffness"
                    | "damping"
                    | "mass"
                    | "allow_discrete"
                    | "behavior"
            ),
            "unknown transition property {key:?}"
        );
    }
    let allow_discrete = match (table.get("allow_discrete"), table.get("behavior")) {
        (Some(value), None) => value
            .as_bool()
            .expect("transition allow_discrete is a bool"),
        (None, Some(value)) => match value.as_str().expect("transition behavior is a string") {
            "allow_discrete" => true,
            "normal" => false,
            other => panic!("unknown transition behavior {other:?}"),
        },
        (Some(_), Some(_)) => panic!("transition declares allow_discrete or behavior, not both"),
        (None, None) => false,
    };
    let parse = |key: &str| {
        parse_number(&Value::from_toml(
            table.get(key).expect("transition property exists").clone(),
        ))
    };
    let delay_ms = table.get("delay_ms").map_or(0.0, |_| parse("delay_ms"));
    assert!(
        delay_ms.is_finite() && delay_ms >= 0.0,
        "transition delay is finite and non-negative"
    );
    let is_spring = table.contains_key("stiffness") || table.contains_key("damping");
    let transition = if is_spring {
        let stiffness = parse("stiffness");
        let damping = parse("damping");
        let mass = table
            .get("mass")
            .map_or(1.0, |value| parse_number(&Value::from_toml(value.clone())));
        assert!(
            stiffness > 0.0 && damping >= 0.0 && mass > 0.0,
            "spring parameters are positive"
        );
        Transition::Spring {
            delay_ms,
            spring: Spring {
                stiffness,
                damping,
                mass,
            },
        }
    } else {
        let duration_ms = parse("duration_ms");
        assert!(
            duration_ms.is_finite() && duration_ms >= 0.0,
            "transition duration is non-negative and finite"
        );
        let easing = match table.get("easing") {
            Some(value) => parse_easing(value),
            None => Easing::Linear,
        };
        Transition::Tween {
            delay_ms,
            duration_ms,
            easing,
        }
    };
    (transition, allow_discrete)
}

fn anchor_text(value: &Value) -> bool {
    let Value::Text(text) = value else {
        return false;
    };
    let trimmed = text.trim();
    trimmed.starts_with("anchor(")
        || trimmed.starts_with("anchor-size(")
        || trimmed.starts_with("anchor_size(")
}

fn parse_anchor_names(value: &Value) -> Vec<String> {
    match value {
        Value::Null => Vec::new(),
        Value::Text(text) => {
            let tokens: Vec<&str> = text
                .split(|character: char| character.is_whitespace() || character == ',')
                .filter(|token| !token.is_empty())
                .collect();
            if tokens.is_empty() || tokens == ["none"] {
                return Vec::new();
            }
            tokens.into_iter().map(parse_anchor_name).collect()
        }
        Value::List(items) => items
            .iter()
            .map(|item| parse_anchor_name(item.as_text().trim()))
            .collect(),
        other => panic!("anchor_name is a dashed identifier, list or none, found {other:?}"),
    }
}

fn parse_position_anchor(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::Text(text) => {
            let trimmed = text.trim();
            if matches!(trimmed, "none" | "normal" | "auto") {
                None
            } else {
                Some(parse_anchor_name(trimmed))
            }
        }
        other => panic!("position_anchor is an anchor name, normal or none, found {other:?}"),
    }
}

fn parse_anchor_name(token: &str) -> String {
    assert!(
        token.starts_with("--")
            && token.len() > 2
            && token[2..].chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '-' | '_')
            }),
        "an anchor name is a dashed identifier, found {token:?}"
    );
    token.to_string()
}

fn parse_anchor_length(value: &Value) -> AnchorLength {
    let text = value.as_text().trim();
    if text.starts_with("anchor-size(") || text.starts_with("anchor_size(") {
        AnchorLength::Size(parse_anchor_size_function(value))
    } else if text.starts_with("anchor(") {
        AnchorLength::Anchor(parse_anchor_function(text))
    } else {
        panic!("an inset anchor value is anchor() or anchor-size(), found {text:?}");
    }
}

fn function_arguments<'a>(text: &'a str, prefixes: &[&str]) -> &'a str {
    let prefix = prefixes
        .iter()
        .find(|prefix| text.starts_with(**prefix))
        .unwrap_or_else(|| panic!("anchor function expected, found {text:?}"));
    text[prefix.len()..]
        .strip_suffix(')')
        .unwrap_or_else(|| panic!("anchor function closes its parenthesis: {text:?}"))
}

fn parse_anchor_fallback(text: &str) -> Option<LengthPercentage> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(LengthPercentage::parse(trimmed).expect("an anchor fallback is a length"))
    }
}

fn parse_anchor_function(text: &str) -> AnchorFunction {
    let inner = function_arguments(text, &["anchor("]);
    let (main, fallback) = match inner.split_once(',') {
        Some((main, fallback)) => (main.trim(), parse_anchor_fallback(fallback)),
        None => (inner.trim(), None),
    };
    let tokens: Vec<&str> = main.split_whitespace().collect();
    assert!(
        !tokens.is_empty() && tokens.len() <= 2,
        "anchor() declares an optional anchor name and a side: {text:?}"
    );
    let mut anchor = None;
    let mut side = None;
    for token in tokens {
        if token.starts_with("--") {
            assert!(
                anchor.is_none(),
                "anchor() declares one anchor name: {text:?}"
            );
            anchor = Some(parse_anchor_name(token));
        } else {
            assert!(side.is_none(), "anchor() declares one side: {text:?}");
            side = Some(parse_anchor_side(token));
        }
    }
    AnchorFunction {
        anchor,
        side: side.unwrap_or(AnchorSide::Center),
        fallback,
    }
}

fn parse_anchor_side(token: &str) -> AnchorSide {
    match token {
        "top" | "y-start" => AnchorSide::Top,
        "right" | "x-end" => AnchorSide::Right,
        "bottom" | "y-end" => AnchorSide::Bottom,
        "left" | "x-start" => AnchorSide::Left,
        "center" => AnchorSide::Center,
        "start" => AnchorSide::Start,
        "end" => AnchorSide::End,
        other => {
            let number = other
                .strip_suffix('%')
                .unwrap_or_else(|| panic!("unknown anchor side {other:?}"));
            let percent: f32 = number
                .parse()
                .unwrap_or_else(|_| panic!("invalid anchor side percentage {other:?}"));
            assert!(
                percent.is_finite() && (0.0..=100.0).contains(&percent),
                "an anchor side percentage lies between zero and one hundred"
            );
            AnchorSide::Percent(percent)
        }
    }
}

fn parse_anchor_size_function(value: &Value) -> AnchorSizeFunction {
    let text = value.as_text().trim();
    assert!(
        text.starts_with("anchor-size(") || text.starts_with("anchor_size("),
        "a sizing anchor value is anchor-size(), found {text:?}"
    );
    let inner = function_arguments(text, &["anchor-size(", "anchor_size("]);
    let (main, fallback) = match inner.split_once(',') {
        Some((main, fallback)) => (main.trim(), parse_anchor_fallback(fallback)),
        None => (inner.trim(), None),
    };
    let tokens: Vec<&str> = main.split_whitespace().collect();
    assert!(
        tokens.len() <= 2,
        "anchor-size() declares an optional anchor name and size: {text:?}"
    );
    let mut anchor = None;
    let mut size = None;
    for token in tokens {
        match token {
            "width" | "inline" => {
                assert!(size.is_none(), "anchor-size() declares one size: {text:?}");
                size = Some(AnchorSize::Width);
            }
            "height" | "block" => {
                assert!(size.is_none(), "anchor-size() declares one size: {text:?}");
                size = Some(AnchorSize::Height);
            }
            "self-inline" | "self_inline" => {
                assert!(size.is_none(), "anchor-size() declares one size: {text:?}");
                size = Some(AnchorSize::SelfInline);
            }
            "self-block" | "self_block" => {
                assert!(size.is_none(), "anchor-size() declares one size: {text:?}");
                size = Some(AnchorSize::SelfBlock);
            }
            other if other.starts_with("--") => {
                assert!(
                    anchor.is_none(),
                    "anchor-size() declares one anchor name: {text:?}"
                );
                anchor = Some(parse_anchor_name(other));
            }
            other => panic!("unknown anchor-size dimension {other:?}"),
        }
    }
    AnchorSizeFunction {
        anchor,
        size,
        fallback,
    }
}

fn parse_position_area_option(value: &Value) -> Option<PositionArea> {
    match value {
        Value::Null => None,
        Value::Text(text) if text.trim() == "none" => None,
        Value::Text(text) => Some(parse_position_area(text)),
        other => panic!("position_area is a position area value or none, found {other:?}"),
    }
}

enum AreaSymbol {
    Horizontal(PositionAreaAxis),
    Vertical(PositionAreaAxis),
    Start { span: bool },
    End { span: bool },
    Center,
    SpanAll,
}

fn parse_area_symbol(token: &str) -> AreaSymbol {
    let normalized = token.strip_prefix("span-").unwrap_or(token);
    let span = token.starts_with("span-");
    let stripped = normalized.strip_prefix("self-").unwrap_or(normalized);
    match (span, stripped) {
        (false, "center") => AreaSymbol::Center,
        (_, "all") => AreaSymbol::SpanAll,
        (false, "start") => AreaSymbol::Start { span: false },
        (true, "start") => AreaSymbol::Start { span: true },
        (false, "end") => AreaSymbol::End { span: false },
        (true, "end") => AreaSymbol::End { span: true },
        (false, "left" | "x-start" | "inline-start") => {
            AreaSymbol::Horizontal(PositionAreaAxis::new(0, 1))
        }
        (true, "left" | "x-start" | "inline-start") => {
            AreaSymbol::Horizontal(PositionAreaAxis::new(0, 2))
        }
        (false, "right" | "x-end" | "inline-end") => {
            AreaSymbol::Horizontal(PositionAreaAxis::new(2, 3))
        }
        (true, "right" | "x-end" | "inline-end") => {
            AreaSymbol::Horizontal(PositionAreaAxis::new(1, 3))
        }
        (false, "top" | "y-start" | "block-start") => {
            AreaSymbol::Vertical(PositionAreaAxis::new(0, 1))
        }
        (true, "top" | "y-start" | "block-start") => {
            AreaSymbol::Vertical(PositionAreaAxis::new(0, 2))
        }
        (false, "bottom" | "y-end" | "block-end") => {
            AreaSymbol::Vertical(PositionAreaAxis::new(2, 3))
        }
        (true, "bottom" | "y-end" | "block-end") => {
            AreaSymbol::Vertical(PositionAreaAxis::new(1, 3))
        }
        _ => panic!("unknown position_area keyword {token:?}"),
    }
}

impl AreaSymbol {
    fn on_axis(&self, horizontal: bool) -> PositionAreaAxis {
        match *self {
            Self::Horizontal(axis) if horizontal => axis,
            Self::Vertical(axis) if !horizontal => axis,
            Self::Start { span: false } => PositionAreaAxis::new(0, 1),
            Self::Start { span: true } => PositionAreaAxis::new(0, 2),
            Self::End { span: false } => PositionAreaAxis::new(2, 3),
            Self::End { span: true } => PositionAreaAxis::new(1, 3),
            Self::Center => PositionAreaAxis::new(1, 2),
            Self::SpanAll => PositionAreaAxis::new(0, 3),
            Self::Horizontal(_) | Self::Vertical(_) => {
                panic!("a physical position_area keyword does not apply to the opposite axis")
            }
        }
    }

    fn physical_axis(&self) -> Option<bool> {
        match self {
            Self::Horizontal(_) => Some(true),
            Self::Vertical(_) => Some(false),
            _ => None,
        }
    }
}

fn parse_position_area(text: &str) -> PositionArea {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    assert!(
        (1..=2).contains(&tokens.len()),
        "position_area declares one or two keywords: {text:?}"
    );
    let symbols: Vec<AreaSymbol> = tokens
        .iter()
        .map(|token| parse_area_symbol(token))
        .collect();
    if symbols.len() == 1 {
        let symbol = &symbols[0];
        return match symbol.physical_axis() {
            Some(true) => PositionArea::new(symbol.on_axis(true), PositionAreaAxis::new(0, 3)),
            Some(false) => PositionArea::new(PositionAreaAxis::new(0, 3), symbol.on_axis(false)),
            None => PositionArea::new(symbol.on_axis(true), symbol.on_axis(false)),
        };
    }
    let first = &symbols[0];
    let second = &symbols[1];
    let (horizontal, vertical) = match (first.physical_axis(), second.physical_axis()) {
        (Some(true), Some(false)) => (first, second),
        (Some(false), Some(true)) => (second, first),
        (Some(true), Some(true)) | (Some(false), Some(false)) => {
            panic!("position_area declares two keywords on the same axis: {text:?}");
        }
        (Some(true), None) => (first, second),
        (None, Some(true)) => (second, first),
        (Some(false), None) => (second, first),
        (None, Some(false)) => (first, second),
        (None, None) => (second, first),
    };
    PositionArea::new(horizontal.on_axis(true), vertical.on_axis(false))
}

fn parse_anchor_scope(value: &Value) -> AnchorScope {
    match value {
        Value::Null => AnchorScope::default(),
        Value::Text(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() || trimmed == "none" {
                return AnchorScope::default();
            }
            if trimmed == "all" {
                return AnchorScope {
                    all: true,
                    names: Vec::new(),
                };
            }
            let names = trimmed
                .split(|character: char| character.is_whitespace() || character == ',')
                .filter(|token| !token.is_empty())
                .map(parse_anchor_name)
                .collect();
            AnchorScope { all: false, names }
        }
        Value::List(items) => {
            let names = items
                .iter()
                .map(|item| parse_anchor_name(item.as_text().trim()))
                .collect();
            AnchorScope { all: false, names }
        }
        other => panic!("anchor_scope is none, all or anchor names, found {other:?}"),
    }
}

fn parse_position_try_order(token: &str) -> PositionTryOrder {
    match token {
        "normal" => PositionTryOrder::Normal,
        "most_width" | "most-width" => PositionTryOrder::MostWidth,
        "most_height" | "most-height" => PositionTryOrder::MostHeight,
        "most_inline_size" | "most-inline-size" => PositionTryOrder::MostInlineSize,
        "most_block_size" | "most-block-size" => PositionTryOrder::MostBlockSize,
        other => panic!("unknown position_try_order {other:?}"),
    }
}

fn parse_position_try_tactic(token: &str) -> Option<PositionTryTactic> {
    let mut tactic = PositionTryTactic::default();
    let mut matched = false;
    for part in token.split_whitespace() {
        let operation = match part {
            "flip-block" => TryTactic::FlipBlock,
            "flip-inline" => TryTactic::FlipInline,
            "flip-start" => TryTactic::FlipStart,
            "flip-x" => TryTactic::FlipX,
            "flip-y" => TryTactic::FlipY,
            _ => return None,
        };
        tactic.operations.push(operation);
        matched = true;
    }
    matched.then_some(tactic)
}

fn parse_position_try_entry(token: &str) -> PositionTryFallback {
    let trimmed = token.trim();
    assert!(!trimmed.is_empty(), "a position_try fallback is not empty");
    if let Some(tactic) = parse_position_try_tactic(trimmed) {
        assert!(
            !tactic.is_empty(),
            "a position_try tactic flips at least one axis"
        );
        return PositionTryFallback::Tactic(tactic);
    }
    assert!(
        !trimmed
            .split_whitespace()
            .any(|part| part.starts_with("--")),
        "position_try custom @position-try names are not supported: {trimmed:?}"
    );
    PositionTryFallback::Area(parse_position_area(trimmed))
}

fn parse_position_try_fallbacks(value: &Value) -> Vec<PositionTryFallback> {
    match value {
        Value::Null => Vec::new(),
        Value::Text(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() || trimmed == "none" {
                return Vec::new();
            }
            trimmed.split(',').map(parse_position_try_entry).collect()
        }
        Value::List(items) => {
            let mut fallbacks = Vec::new();
            for item in items {
                let text = item.as_text();
                if text.trim() == "none" {
                    continue;
                }
                for part in text.split(',') {
                    fallbacks.push(parse_position_try_entry(part));
                }
            }
            fallbacks
        }
        other => panic!("position_try_fallbacks is a keyword list, found {other:?}"),
    }
}

fn parse_position_try(value: &Value) -> (Option<PositionTryOrder>, Vec<PositionTryFallback>) {
    let text = value.as_text().trim();
    if text.is_empty() || text == "none" || text == "normal" {
        return (
            (text == "normal").then_some(PositionTryOrder::Normal),
            Vec::new(),
        );
    }
    let mut tokens = text.splitn(2, char::is_whitespace);
    let first = tokens.next().expect("position_try declares a value");
    if matches!(
        first,
        "normal"
            | "most-width"
            | "most-height"
            | "most-inline-size"
            | "most-block-size"
            | "most_width"
            | "most_height"
            | "most_inline_size"
            | "most_block_size"
    ) {
        let order = parse_position_try_order(first);
        let rest = tokens.next().unwrap_or("none").trim();
        return (
            Some(order),
            parse_position_try_fallbacks(&Value::Text(rest.to_string())),
        );
    }
    (None, parse_position_try_fallbacks(value))
}

fn split_css_values(text: &str) -> Vec<&str> {
    let mut values = Vec::new();
    let mut depth = 0usize;
    let mut start = None;
    for (index, character) in text.char_indices() {
        match character {
            '(' => {
                depth += 1;
                start.get_or_insert(index);
            }
            ')' => {
                depth = depth.checked_sub(1).expect("CSS value parentheses balance");
                start.get_or_insert(index);
            }
            character if character.is_whitespace() && depth == 0 => {
                if let Some(begin) = start.take() {
                    values.push(text[begin..index].trim());
                }
            }
            _ => {
                start.get_or_insert(index);
            }
        }
    }
    assert_eq!(depth, 0, "CSS value parentheses balance: {text:?}");
    if let Some(begin) = start {
        values.push(text[begin..].trim());
    }
    values
        .into_iter()
        .filter(|value| !value.is_empty())
        .collect()
}

fn parse_text_indent(value: &Value) -> TextIndent {
    match value {
        Value::Int(_) | Value::Float(_) => TextIndent {
            amount: LengthPercentage::Px(parse_number(value)),
            each_line: false,
            hanging: false,
        },
        Value::Text(text) => {
            let tokens = split_css_values(text);
            assert!(
                !tokens.is_empty(),
                "text_indent declares a length or percentage"
            );
            let mut amount = None;
            let mut each_line = false;
            let mut hanging = false;
            for token in tokens {
                match token {
                    "each-line" | "each_line" => {
                        assert!(!each_line, "text_indent declares each-line once");
                        each_line = true;
                    }
                    "hanging" => {
                        assert!(!hanging, "text_indent declares hanging once");
                        hanging = true;
                    }
                    length => {
                        assert!(
                            amount.is_none(),
                            "text_indent declares one length or percentage"
                        );
                        amount = Some(
                            LengthPercentage::parse(length)
                                .unwrap_or_else(|| panic!("invalid text_indent {length:?}")),
                        );
                    }
                }
            }
            TextIndent {
                amount: amount.expect("text_indent declares a length or percentage"),
                each_line,
                hanging,
            }
        }
        other => panic!("text_indent is a length or percentage, found {other:?}"),
    }
}

fn parse_margin_edge(value: &Value) -> (f32, Option<AnchorLength>) {
    match value {
        Value::Int(_) | Value::Float(_) => (parse_number(value), None),
        Value::Text(_) if anchor_text(value) => (0.0, Some(parse_anchor_length(value))),
        other => panic!("a margin edge is a number or anchor function, found {other:?}"),
    }
}

fn parse_margin(value: &Value) -> (Edges, [Option<AnchorLength>; 4]) {
    let edges_from = |values: [f32; 4]| Edges::new(values[0], values[1], values[2], values[3]);
    match value {
        Value::Int(_) | Value::Float(_) => {
            let edge = parse_number(value);
            (Edges::all(edge), [None, None, None, None])
        }
        Value::Text(_) if anchor_text(value) => {
            let anchor = parse_anchor_length(value);
            (
                Edges::ZERO,
                [
                    Some(anchor.clone()),
                    Some(anchor.clone()),
                    Some(anchor.clone()),
                    Some(anchor),
                ],
            )
        }
        Value::List(items) if items.len() == 2 => {
            let (vertical, vertical_anchor) = parse_margin_edge(&items[0]);
            let (horizontal, horizontal_anchor) = parse_margin_edge(&items[1]);
            (
                edges_from([vertical, horizontal, vertical, horizontal]),
                [
                    vertical_anchor.clone(),
                    horizontal_anchor.clone(),
                    vertical_anchor,
                    horizontal_anchor,
                ],
            )
        }
        Value::List(items) if items.len() == 4 => {
            let parsed: Vec<(f32, Option<AnchorLength>)> =
                items.iter().map(parse_margin_edge).collect();
            (
                edges_from([parsed[0].0, parsed[1].0, parsed[2].0, parsed[3].0]),
                [
                    parsed[0].1.clone(),
                    parsed[1].1.clone(),
                    parsed[2].1.clone(),
                    parsed[3].1.clone(),
                ],
            )
        }
        Value::Table(table) => {
            let mut values = [0.0_f32; 4];
            let mut anchors: [Option<AnchorLength>; 4] = [None, None, None, None];
            for key in table.keys() {
                let index = match key.as_str() {
                    "top" => 0,
                    "right" => 1,
                    "bottom" => 2,
                    "left" => 3,
                    other => panic!("unknown margin property {other:?}"),
                };
                let (edge, anchor) =
                    parse_margin_edge(table.get(key).expect("the margin key came from the table"));
                values[index] = edge;
                anchors[index] = anchor;
            }
            (edges_from(values), anchors)
        }
        other => panic!("expected edges, found {other:?}"),
    }
}

fn parse_name(value: &Toml) -> &str {
    value.as_str().expect("an enum value is a string")
}

fn parse_name_value(value: &Value) -> &str {
    value.as_text()
}

fn parse_number(value: &Value) -> f32 {
    match value {
        Value::Int(number) => *number as f32,
        Value::Float(number) => *number as f32,
        other => panic!("expected a number, found {other:?}"),
    }
}

fn parse_dimension(value: &Value) -> Dimension {
    match value {
        Value::Int(_) | Value::Float(_) => Dimension::Length(parse_number(value)),
        Value::Text(text) => {
            dimension_keyword(text).unwrap_or_else(|| panic!("unknown dimension {text:?}"))
        }
        other => panic!("expected a dimension, found {other:?}"),
    }
}

fn dimension_keyword(text: &str) -> Option<Dimension> {
    let trimmed = text.trim();
    match trimmed {
        "auto" => return Some(Dimension::Auto),
        "min_content" => return Some(Dimension::MinContent),
        "max_content" => return Some(Dimension::MaxContent),
        "fit_content" => return Some(Dimension::FitContent),
        "stretch" => return Some(Dimension::Stretch),
        "content" => return Some(Dimension::Content),
        _ => {}
    }
    if let Some(number) = trimmed.strip_suffix('%') {
        return Some(Dimension::Percent(
            number.parse().expect("a percentage number"),
        ));
    }
    if let Some(number) = trimmed.strip_suffix("px") {
        return Some(Dimension::Length(number.parse().expect("a pixel number")));
    }
    if let Some(inner) = trimmed
        .strip_prefix("fit_content(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let inner = inner.trim();
        if let Some(number) = inner.strip_suffix('%') {
            let limit: f32 = number.parse().expect("a fit_content percentage number");
            assert!(
                limit.is_finite() && limit >= 0.0,
                "a fit_content percentage is finite and non-negative"
            );
            return Some(Dimension::FitContentPercent(limit));
        }
        if let Some(number) = inner.strip_suffix("px") {
            let limit: f32 = number.parse().expect("a fit_content pixel number");
            assert!(
                limit.is_finite() && limit >= 0.0,
                "a fit_content length is finite and non-negative"
            );
            return Some(Dimension::FitContentPx(limit));
        }
        let limit: f32 = inner.parse().expect("a fit_content length");
        assert!(
            limit.is_finite() && limit >= 0.0,
            "a fit_content length is finite and non-negative"
        );
        return Some(Dimension::FitContentPx(limit));
    }
    None
}

fn parse_grid_tracks(value: &Value, allow_repeat: bool) -> Vec<GridTrack> {
    let tracks = match value {
        Value::Text(text) if text.trim().eq_ignore_ascii_case("none") => Vec::new(),
        Value::List(items) => items
            .iter()
            .map(|item| parse_grid_track_value(item, allow_repeat))
            .collect(),
        other => panic!("grid tracks are an array, subgrid or none, found {other:?}"),
    };
    if allow_repeat {
        let auto_repeats = tracks.iter().filter(|track| track.is_auto_repeat()).count();
        assert!(
            auto_repeats <= 1,
            "a grid template declares at most one auto-fill or auto-fit repeat"
        );
        if auto_repeats == 1 {
            for track in &tracks {
                match track {
                    GridTrack::Repeat { tracks, .. } => {
                        for inner in tracks {
                            assert!(
                                inner.is_fixed_size(),
                                "an auto-repeated grid track has a fixed size"
                            );
                        }
                    }
                    other => assert!(
                        other.is_fixed_size(),
                        "a grid template with an auto repeat contains only fixed sizes"
                    ),
                }
            }
        }
    }
    tracks
}

fn parse_grid_track_value(value: &Value, allow_repeat: bool) -> GridTrack {
    match value {
        Value::Int(_) | Value::Float(_) => {
            let length = parse_number(value);
            assert!(
                length.is_finite() && length >= 0.0,
                "a grid track length is non-negative and finite"
            );
            GridTrack::Breadth(GridTrackBreadth::Length(length))
        }
        Value::Text(text) => parse_grid_track_text(text, allow_repeat),
        other => panic!("expected a grid track, found {other:?}"),
    }
}

fn parse_grid_track_text(text: &str, allow_repeat: bool) -> GridTrack {
    let trimmed = text.trim();
    if let Some(inner) = trimmed
        .strip_prefix("repeat(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        assert!(
            allow_repeat,
            "a grid repeat is only valid in grid_template_columns or grid_template_rows: {text:?}"
        );
        return parse_grid_repeat(inner);
    }
    if let Some(inner) = trimmed
        .strip_prefix("minmax(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let (minimum, maximum) = inner
            .split_once(',')
            .unwrap_or_else(|| panic!("a grid minmax track declares two bounds: {text:?}"));
        let minimum = parse_grid_breadth(minimum.trim());
        let maximum = parse_grid_breadth(maximum.trim());
        assert!(
            !matches!(minimum, GridTrackBreadth::Fraction(_)),
            "a grid minmax lower bound cannot be a fraction: {text:?}"
        );
        GridTrack::MinMax(minimum, maximum)
    } else {
        GridTrack::Breadth(parse_grid_breadth(trimmed))
    }
}

fn parse_grid_repeat(inner: &str) -> GridTrack {
    let (count_text, tracks_text) = inner
        .split_once(',')
        .unwrap_or_else(|| panic!("a grid repeat declares a count and tracks: {inner:?}"));
    let count_text = count_text.trim();
    let count = match count_text {
        "auto-fill" => GridRepeat::AutoFill,
        "auto-fit" => GridRepeat::AutoFit,
        other => {
            let count: u16 = other
                .parse()
                .unwrap_or_else(|_| panic!("invalid grid repeat count {other:?}"));
            assert!(count > 0, "a grid repeat count is positive");
            GridRepeat::Count(count)
        }
    };
    let tokens = split_grid_track_tokens(tracks_text);
    assert!(
        !tokens.is_empty(),
        "a grid repeat declares at least one track: {inner:?}"
    );
    let tracks = tokens
        .into_iter()
        .map(|token| parse_grid_track_text(token, false))
        .collect();
    GridTrack::Repeat { count, tracks }
}

fn split_grid_track_tokens(source: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut depth = 0u32;
    let mut start = None;
    for (index, character) in source.char_indices() {
        match character {
            '(' => {
                depth += 1;
                start.get_or_insert(index);
            }
            ')' => {
                depth = depth
                    .checked_sub(1)
                    .expect("grid track parentheses balance");
                start.get_or_insert(index);
            }
            c if c.is_whitespace() && depth == 0 => {
                if let Some(begin) = start.take() {
                    tokens.push(source[begin..index].trim());
                }
            }
            _ => {
                start.get_or_insert(index);
            }
        }
    }
    assert_eq!(depth, 0, "grid track parentheses balance: {source:?}");
    if let Some(begin) = start {
        tokens.push(source[begin..].trim());
    }
    tokens
        .into_iter()
        .filter(|token| !token.is_empty())
        .collect()
}

fn parse_grid_breadth(text: &str) -> GridTrackBreadth {
    match text {
        "auto" => GridTrackBreadth::Auto,
        "min_content" => GridTrackBreadth::MinContent,
        "max_content" => GridTrackBreadth::MaxContent,
        other => {
            if let Some(number) = other.strip_suffix("fr") {
                let fraction: f32 = number
                    .parse()
                    .unwrap_or_else(|_| panic!("invalid grid fraction {other:?}"));
                assert!(
                    fraction.is_finite() && fraction > 0.0,
                    "a grid fraction is positive and finite"
                );
                GridTrackBreadth::Fraction(fraction)
            } else if let Some(number) = other.strip_suffix('%') {
                let percent: f32 = number
                    .parse()
                    .unwrap_or_else(|_| panic!("invalid grid percentage {other:?}"));
                assert!(
                    percent.is_finite() && percent >= 0.0,
                    "a grid percentage is non-negative and finite"
                );
                GridTrackBreadth::Percent(percent)
            } else if let Some(number) = other.strip_suffix("px") {
                let length: f32 = number
                    .parse()
                    .unwrap_or_else(|_| panic!("invalid grid length {other:?}"));
                assert!(
                    length.is_finite() && length >= 0.0,
                    "a grid length is non-negative and finite"
                );
                GridTrackBreadth::Length(length)
            } else {
                let length: f32 = other
                    .parse()
                    .unwrap_or_else(|_| panic!("unknown grid track {other:?}"));
                assert!(
                    length.is_finite() && length >= 0.0,
                    "a grid track length is non-negative and finite"
                );
                GridTrackBreadth::Length(length)
            }
        }
    }
}

fn parse_grid_template_areas(value: &Value) -> GridTemplateAreas {
    match value {
        Value::Text(text) if text.trim().eq_ignore_ascii_case("none") => {
            GridTemplateAreas::default()
        }
        Value::List(items) => {
            assert!(
                !items.is_empty(),
                "grid_template_areas declares at least one row"
            );
            let rows: Vec<Vec<&str>> = items
                .iter()
                .map(|item| item.as_text().split_whitespace().collect())
                .collect();
            let column_count = rows[0].len();
            assert!(
                column_count > 0,
                "a grid_template_areas row declares at least one cell"
            );
            for row in &rows {
                assert_eq!(
                    row.len(),
                    column_count,
                    "grid_template_areas rows have the same number of cells"
                );
            }
            let row_count = u16::try_from(rows.len()).expect("grid_template_areas rows fit in u16");
            let column_count =
                u16::try_from(column_count).expect("grid_template_areas columns fit in u16");
            let mut areas: Vec<GridTemplateArea> = Vec::new();
            for (row_index, row) in rows.iter().enumerate() {
                for (column_index, cell) in row.iter().enumerate() {
                    if *cell == "." {
                        continue;
                    }
                    validate_grid_area_name(cell);
                    let row_start = row_index as u16 + 1;
                    let row_end = row_index as u16 + 2;
                    let column_start = column_index as u16 + 1;
                    let column_end = column_index as u16 + 2;
                    if let Some(area) = areas.iter_mut().find(|area| area.name == *cell) {
                        area.row_start = area.row_start.min(row_start);
                        area.row_end = area.row_end.max(row_end);
                        area.column_start = area.column_start.min(column_start);
                        area.column_end = area.column_end.max(column_end);
                    } else {
                        areas.push(GridTemplateArea {
                            name: (*cell).to_string(),
                            row_start,
                            row_end,
                            column_start,
                            column_end,
                        });
                    }
                }
            }
            for area in &areas {
                for row in &rows[(area.row_start - 1) as usize..(area.row_end - 1) as usize] {
                    for cell in
                        &row[(area.column_start - 1) as usize..(area.column_end - 1) as usize]
                    {
                        assert_eq!(
                            *cell,
                            area.name.as_str(),
                            "grid area {:?} forms a rectangle",
                            area.name
                        );
                    }
                }
            }
            GridTemplateAreas {
                areas,
                row_count,
                column_count,
            }
        }
        other => {
            panic!("grid_template_areas is an array of row strings or none, found {other:?}")
        }
    }
}

fn validate_grid_area_name(name: &str) {
    assert!(
        !name.is_empty()
            && name != "."
            && !name.starts_with("--")
            && !name.chars().all(|character| character.is_ascii_digit())
            && name.chars().all(
                |character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_')
            ),
        "invalid grid area name {name:?}"
    );
}

fn parse_grid_area(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::Text(text) => {
            let trimmed = text.trim();
            if trimmed.eq_ignore_ascii_case("none") || trimmed.eq_ignore_ascii_case("auto") {
                None
            } else {
                validate_grid_area_name(trimmed);
                Some(trimmed.to_string())
            }
        }
        other => panic!("grid_area is a name, auto or none, found {other:?}"),
    }
}

fn parse_grid_axis(value: &Value) -> GridAxisPlacement {
    match value {
        Value::Int(line) => GridAxisPlacement {
            start: grid_line(*line),
            end: GridPlacement::Auto,
        },
        Value::Text(text) => {
            let trimmed = text.trim();
            if trimmed == "auto" {
                return GridAxisPlacement::default();
            }
            match trimmed.split_once('/') {
                Some((start, end)) => GridAxisPlacement {
                    start: parse_grid_placement(start.trim()),
                    end: parse_grid_placement(end.trim()),
                },
                None => GridAxisPlacement {
                    start: parse_grid_placement(trimmed),
                    end: GridPlacement::Auto,
                },
            }
        }
        other => panic!("expected a grid placement, found {other:?}"),
    }
}

fn grid_line(line: i64) -> GridPlacement {
    assert!(line != 0, "a grid line index is non-zero");
    GridPlacement::Line(i16::try_from(line).expect("a grid line index fits in i16"))
}

fn parse_grid_placement(text: &str) -> GridPlacement {
    if text == "auto" {
        return GridPlacement::Auto;
    }
    if let Some(number) = text.strip_prefix("span") {
        let span: u16 = number
            .trim()
            .parse()
            .unwrap_or_else(|_| panic!("invalid grid span {text:?}"));
        assert!(span > 0, "a grid span is positive");
        return GridPlacement::Span(span);
    }
    let line: i64 = text
        .parse()
        .unwrap_or_else(|_| panic!("unknown grid placement {text:?}"));
    grid_line(line)
}

fn parse_edges(value: &Value) -> Edges {
    match value {
        Value::Int(_) | Value::Float(_) => Edges::all(parse_number(value)),
        Value::List(items) if items.len() == 2 => {
            let vertical = parse_number(&items[0]);
            let horizontal = parse_number(&items[1]);
            Edges::new(vertical, horizontal, vertical, horizontal)
        }
        Value::List(items) if items.len() == 4 => Edges::new(
            parse_number(&items[0]),
            parse_number(&items[1]),
            parse_number(&items[2]),
            parse_number(&items[3]),
        ),
        Value::Table(table) => Edges::new(
            table.get("top").map_or(0.0, parse_number),
            table.get("right").map_or(0.0, parse_number),
            table.get("bottom").map_or(0.0, parse_number),
            table.get("left").map_or(0.0, parse_number),
        ),
        other => panic!("expected edges, found {other:?}"),
    }
}

fn parse_corners(value: &Value) -> Corners {
    match value {
        Value::Int(_) | Value::Float(_) => Corners::all(parse_number(value)),
        Value::List(items) if items.len() == 4 => Corners {
            top_left: parse_number(&items[0]),
            top_right: parse_number(&items[1]),
            bottom_right: parse_number(&items[2]),
            bottom_left: parse_number(&items[3]),
        },
        Value::Table(table) => Corners {
            top_left: table.get("top_left").map_or(0.0, parse_number),
            top_right: table.get("top_right").map_or(0.0, parse_number),
            bottom_right: table.get("bottom_right").map_or(0.0, parse_number),
            bottom_left: table.get("bottom_left").map_or(0.0, parse_number),
        },
        other => panic!("expected corners, found {other:?}"),
    }
}

fn parse_color(value: &Value) -> Color {
    Color::parse(value.as_text())
}

fn parse_border_colors(value: &Value) -> BorderColors {
    match value {
        Value::Text(_) => BorderColors::all(parse_color(value)),
        Value::List(items) if items.len() == 2 => {
            let vertical = parse_color(&items[0]);
            let horizontal = parse_color(&items[1]);
            BorderColors {
                top: vertical,
                right: horizontal,
                bottom: vertical,
                left: horizontal,
            }
        }
        Value::List(items) if items.len() == 4 => BorderColors {
            top: parse_color(&items[0]),
            right: parse_color(&items[1]),
            bottom: parse_color(&items[2]),
            left: parse_color(&items[3]),
        },
        Value::Table(table) => {
            for key in table.keys() {
                assert!(
                    matches!(key.as_str(), "top" | "right" | "bottom" | "left"),
                    "unknown border_color property {key:?}"
                );
            }
            let side = |key: &str| {
                table
                    .get(key)
                    .unwrap_or_else(|| panic!("border_color table declares {key}"))
            };
            BorderColors {
                top: parse_color(side("top")),
                right: parse_color(side("right")),
                bottom: parse_color(side("bottom")),
                left: parse_color(side("left")),
            }
        }
        other => panic!("expected a border color or color edges, found {other:?}"),
    }
}

fn parse_border_style(text: &str) -> BorderStyle {
    match text {
        "solid" => BorderStyle::Solid,
        "dashed" => BorderStyle::Dashed,
        "dotted" => BorderStyle::Dotted,
        other => panic!("unknown border style {other:?}"),
    }
}

fn parse_border_styles(value: &Value) -> BorderStyles {
    match value {
        Value::Text(_) => BorderStyles::all(parse_border_style(value.as_text())),
        Value::List(items) if items.len() == 2 => {
            let vertical = parse_border_style(items[0].as_text());
            let horizontal = parse_border_style(items[1].as_text());
            BorderStyles {
                top: vertical,
                right: horizontal,
                bottom: vertical,
                left: horizontal,
            }
        }
        Value::List(items) if items.len() == 4 => BorderStyles {
            top: parse_border_style(items[0].as_text()),
            right: parse_border_style(items[1].as_text()),
            bottom: parse_border_style(items[2].as_text()),
            left: parse_border_style(items[3].as_text()),
        },
        Value::Table(table) => {
            for key in table.keys() {
                assert!(
                    matches!(key.as_str(), "top" | "right" | "bottom" | "left"),
                    "unknown border_style property {key:?}"
                );
            }
            let side = |key: &str| {
                table
                    .get(key)
                    .unwrap_or_else(|| panic!("border_style table declares {key}"))
            };
            BorderStyles {
                top: parse_border_style(side("top").as_text()),
                right: parse_border_style(side("right").as_text()),
                bottom: parse_border_style(side("bottom").as_text()),
                left: parse_border_style(side("left").as_text()),
            }
        }
        other => panic!("expected a border style or style edges, found {other:?}"),
    }
}

fn parse_background(value: &Value) -> Background {
    match value {
        Value::List(items) => {
            assert!(
                !items.is_empty(),
                "a background layer list declares at least one layer"
            );
            Background::from_layers(
                items
                    .iter()
                    .map(|layer| match layer {
                        Value::Text(text) if text == "none" => {
                            panic!("a background layer list does not contain none")
                        }
                        other => parse_background_layer(other),
                    })
                    .collect(),
            )
        }
        Value::Text(text) if text == "none" => Background::none(),
        other => Background::from_layers(vec![parse_background_layer(other)]),
    }
}

fn parse_background_layer(value: &Value) -> BackgroundLayer {
    match value {
        Value::Text(text) if text == "none" => panic!("a background layer is not none"),
        Value::Text(_) => BackgroundLayer::Solid(parse_color(value)),
        Value::Table(table) => {
            if table.contains_key("image") || table.contains_key("source") {
                parse_image_background(table)
            } else {
                parse_gradient_background(table)
            }
        }
        other => panic!("expected a background layer, found {other:?}"),
    }
}

fn parse_image_background(table: &BTreeMap<String, Value>) -> BackgroundLayer {
    for key in table.keys() {
        assert!(
            matches!(key.as_str(), "image" | "source" | "fit" | "slice"),
            "unknown image background property {key:?}"
        );
    }
    let source = match (table.get("image"), table.get("source")) {
        (Some(value), None) | (None, Some(value)) => value.as_text().to_string(),
        _ => panic!("an image background declares exactly one image source"),
    };
    assert!(
        !source.is_empty(),
        "an image background source is not empty"
    );
    let fit = match table.get("fit") {
        None => ImageFit::Fill,
        Some(value) => match parse_name_value(value) {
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
    BackgroundLayer::Image(ImageBackground { source, fit, slice })
}

fn parse_optional_gradient(value: &Value, property: &str) -> Option<Gradient> {
    match value {
        Value::Text(text) if text == "none" => None,
        Value::Table(table) => Some(parse_gradient(table)),
        other => panic!("expected a {property} gradient or none, found {other:?}"),
    }
}

fn parse_mask(value: &Value) -> Option<Gradient> {
    parse_optional_gradient(value, "mask")
}

fn parse_gradient_background(table: &BTreeMap<String, Value>) -> BackgroundLayer {
    BackgroundLayer::Gradient(parse_gradient(table))
}

fn parse_gradient(table: &BTreeMap<String, Value>) -> Gradient {
    for key in table.keys() {
        assert!(
            matches!(
                key.as_str(),
                "stops"
                    | "from"
                    | "to"
                    | "direction"
                    | "angle"
                    | "kind"
                    | "center"
                    | "radius"
                    | "start_angle"
            ),
            "unknown gradient property {key:?}"
        );
    }
    let kind_name = table.get("kind").map_or("linear", parse_name_value);
    let (kind_name, repeating) = if let Some(base) = kind_name.strip_prefix("repeating_") {
        (base, true)
    } else {
        (kind_name, false)
    };
    let kind = match kind_name {
        "linear" => {
            assert!(
                !table.contains_key("center")
                    && !table.contains_key("radius")
                    && !table.contains_key("start_angle"),
                "a linear gradient declares direction or angle only"
            );
            let direction = match (table.get("direction"), table.get("angle")) {
                (Some(_), Some(_)) => panic!("a gradient declares direction or angle, not both"),
                (Some(direction), None) => match parse_name_value(direction) {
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
            GradientKind::Linear(direction)
        }
        "radial" => {
            assert!(
                !table.contains_key("direction")
                    && !table.contains_key("angle")
                    && !table.contains_key("start_angle"),
                "a radial gradient declares no direction or angle"
            );
            let center = table
                .get("center")
                .map_or([0.5, 0.5], parse_gradient_center);
            let radius = table.get("radius").map_or(0.5, parse_number);
            assert!(
                radius.is_finite() && radius > 0.0,
                "a radial gradient radius is positive and finite"
            );
            GradientKind::Radial { center, radius }
        }
        "conic" => {
            assert!(
                !table.contains_key("direction")
                    && !table.contains_key("angle")
                    && !table.contains_key("radius"),
                "a conic gradient declares no direction or radius"
            );
            let center = table
                .get("center")
                .map_or([0.5, 0.5], parse_gradient_center);
            let start_angle = table.get("start_angle").map_or(0.0, parse_number);
            assert!(
                start_angle.is_finite(),
                "a conic gradient start angle is finite"
            );
            GradientKind::Conic {
                center,
                start_angle,
            }
        }
        other => panic!("unknown gradient kind {other:?}"),
    };
    let stops = match table.get("stops") {
        Some(value) => {
            assert!(
                !table.contains_key("from") && !table.contains_key("to"),
                "a gradient declares stops or from/to colors, not both"
            );
            let items = match value {
                Value::List(items) => items,
                other => panic!("gradient stops are an array of tables, found {other:?}"),
            };
            assert!(!items.is_empty(), "a gradient declares at least one stop");
            let stops: Vec<GradientStop> = items
                .iter()
                .map(|item| {
                    let stop = item.as_table();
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
    Gradient {
        stops,
        kind,
        repeating,
    }
}

fn parse_gradient_center(value: &Value) -> [f32; 2] {
    let items = match value {
        Value::List(items) => items,
        other => panic!("a gradient center is an [x, y] pair, found {other:?}"),
    };
    assert!(
        items.len() == 2,
        "a gradient center declares exactly two coordinates"
    );
    let x = parse_number(&items[0]);
    let y = parse_number(&items[1]);
    assert!(
        x.is_finite() && y.is_finite(),
        "gradient center coordinates are finite"
    );
    [x, y]
}

fn parse_box_shadows(value: &Value) -> Vec<BoxShadow> {
    let parse_one = |table: &BTreeMap<String, Value>| {
        for key in table.keys() {
            assert!(
                matches!(
                    key.as_str(),
                    "x" | "y" | "offset_x" | "offset_y" | "blur" | "spread" | "color" | "inset"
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
        let inset = table
            .get("inset")
            .map(|value| value.as_bool())
            .unwrap_or(false);
        BoxShadow {
            x,
            y,
            blur,
            spread,
            color,
            inset,
        }
    };
    match value {
        Value::Table(table) => vec![parse_one(table)],
        Value::List(items) => items
            .iter()
            .map(|item| parse_one(item.as_table()))
            .collect(),
        other => panic!("expected a box shadow table or array, found {other:?}"),
    }
}
