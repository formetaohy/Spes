use crate::drag::DragSourceSpec;
use crate::popover::{POPOVER_Z_INDEX, PopoverSpec};
use crate::range::NumericValue;
use crate::style::{
    Display, LiveRegion, Position, Role, SortDirection, StateFlags, StateStyles, Style,
    StyleBinding, StyleLayer, TextStyleMask, TextStylePatch, Transition, VariableBinding,
    Visibility,
};
use crate::validation::Validation;
use crate::window::WindowAction;
use spes_data::{
    Date, DateTime, Expression, Path, RichDocument, Scope, Store, Template, Time, Value, Weekday,
    format_date, format_datetime, format_time, parse_date, parse_datetime, parse_time,
    path_dependencies, resolve_value,
};
use spes_input::KeyChord;
use spes_locale::{
    MESSAGE_VALIDATION_DATE_AFTER_MAX, MESSAGE_VALIDATION_DATE_BEFORE_MIN,
    MESSAGE_VALIDATION_DATETIME_AFTER_MAX, MESSAGE_VALIDATION_DATETIME_BEFORE_MIN,
    MESSAGE_VALIDATION_TIME_AFTER_MAX, MESSAGE_VALIDATION_TIME_BEFORE_MIN,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

slotmap::new_key_type! {
    pub struct NodeId;
}

impl NodeId {
    pub fn as_u64(self) -> u64 {
        slotmap::Key::data(&self).as_ffi()
    }

    pub fn from_u64(value: u64) -> Self {
        slotmap::KeyData::from_ffi(value).into()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SemanticMode {
    #[default]
    Normal,
    Transparent,
    Hidden,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Container,
    Text,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextSpan {
    pub text: Template,
    pub style: TextStylePatch,
    pub bindings: Vec<StyleBinding>,
}

impl TextSpan {
    pub fn new(text: Template) -> Self {
        Self {
            text,
            style: TextStylePatch::default(),
            bindings: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedSpan {
    pub text: String,
    pub style: TextStylePatch,
}

enum PendingSpan {
    Plain {
        content: String,
        style: TextStylePatch,
        bindings: Vec<StyleBinding>,
    },
    Rich {
        rich: spes_data::RichText,
        style: TextStylePatch,
        bindings: Vec<StyleBinding>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedNode {
    pub text: Option<String>,
    pub spans: Vec<ResolvedSpan>,
    pub document: Option<RichDocument>,
    pub label: Option<String>,
    pub description: Option<String>,
    pub href: Option<String>,
    pub placeholder: Option<String>,
    pub tooltip: Option<String>,
    pub checked: Option<bool>,
    pub selected: Option<bool>,
    pub expanded: Option<bool>,
    pub multiselectable: bool,
    pub sort_direction: Option<SortDirection>,
    pub required: bool,
    pub read_only: bool,
    pub live: LiveRegion,
    pub visible: bool,
    pub disabled: bool,
    pub modal: bool,
    pub validation_error: Option<String>,
    pub numeric: Option<NumericValue>,
    pub row_index: Option<u32>,
    pub column_index: Option<u32>,
    pub row_count: Option<u32>,
    pub column_count: Option<u32>,
    pub level: Option<u32>,
    pub position_in_set: Option<u32>,
    pub size_of_set: Option<u32>,
    pub select: Option<ResolvedSelect>,
    pub date: Option<ResolvedDate>,
    pub time: Option<ResolvedTime>,
    pub datetime: Option<ResolvedDateTime>,
    pub style: Style,
    pub effective_zoom: f32,
}

impl ResolvedNode {
    pub fn resolve_color_scheme(&mut self, scheme: crate::theme::ColorScheme) {
        self.style.resolve_color_scheme(scheme);
        for span in &mut self.spans {
            span.style.resolve_color_scheme(scheme);
        }
    }

    pub fn apply_zoom_factor(&mut self, factor: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            panic!("an effective zoom factor is positive and finite");
        }
        if (factor - 1.0).abs() <= f32::EPSILON {
            return;
        }
        self.style.scale_zoom(factor);
        for span in &mut self.spans {
            span.style.scale_zoom(factor);
        }
        self.effective_zoom *= factor;
    }

    pub fn is_rendered(&self) -> bool {
        self.visible && self.style.display != Display::None
    }

    pub fn is_shown(&self) -> bool {
        self.is_rendered() && self.style.visibility == Visibility::Visible
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SelectOption {
    label: String,
    value: Value,
    disabled: bool,
}

impl SelectOption {
    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn value(&self) -> &Value {
        &self.value
    }

    pub fn disabled(&self) -> bool {
        self.disabled
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedSelect {
    options: Vec<SelectOption>,
    value: Value,
    selected: Vec<usize>,
    display: String,
}

impl ResolvedSelect {
    pub fn options(&self) -> &[SelectOption] {
        &self.options
    }

    pub fn value(&self) -> &Value {
        &self.value
    }

    pub fn selected(&self) -> &[usize] {
        &self.selected
    }

    pub fn is_selected(&self, index: usize) -> bool {
        self.selected.contains(&index)
    }

    pub fn display(&self) -> &str {
        &self.display
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedDate {
    value: Option<Date>,
    min: Option<Date>,
    max: Option<Date>,
    display: String,
    week_start: Weekday,
}

impl ResolvedDate {
    pub fn value(&self) -> Option<Date> {
        self.value
    }

    pub fn min(&self) -> Option<Date> {
        self.min
    }

    pub fn max(&self) -> Option<Date> {
        self.max
    }

    pub fn display(&self) -> &str {
        &self.display
    }

    pub fn week_start(&self) -> Weekday {
        self.week_start
    }

    pub fn is_enabled(&self, date: Date) -> bool {
        self.min.is_none_or(|min| date >= min) && self.max.is_none_or(|max| date <= max)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedTime {
    value: Option<Time>,
    min: Option<Time>,
    max: Option<Time>,
    display: String,
}

impl ResolvedTime {
    pub fn value(&self) -> Option<Time> {
        self.value
    }

    pub fn min(&self) -> Option<Time> {
        self.min
    }

    pub fn max(&self) -> Option<Time> {
        self.max
    }

    pub fn display(&self) -> &str {
        &self.display
    }

    pub fn is_enabled(&self, time: Time) -> bool {
        self.min.is_none_or(|min| time >= min) && self.max.is_none_or(|max| time <= max)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedDateTime {
    value: Option<DateTime>,
    min: Option<DateTime>,
    max: Option<DateTime>,
    display: String,
}

impl ResolvedDateTime {
    pub fn value(&self) -> Option<DateTime> {
        self.value
    }

    pub fn min(&self) -> Option<DateTime> {
        self.min
    }

    pub fn max(&self) -> Option<DateTime> {
        self.max
    }

    pub fn display(&self) -> &str {
        &self.display
    }

    pub fn is_enabled(&self, datetime: DateTime) -> bool {
        self.min.is_none_or(|min| datetime >= min) && self.max.is_none_or(|max| datetime <= max)
    }
}

fn parse_select_option(value: &Value) -> SelectOption {
    match value {
        Value::Text(_)
        | Value::Int(_)
        | Value::Float(_)
        | Value::Bool(_)
        | Value::Date(_)
        | Value::Time(_)
        | Value::DateTime(_) => SelectOption {
            label: value.display_text(),
            value: value.clone(),
            disabled: false,
        },
        Value::Table(table) => {
            for key in table.keys() {
                assert!(
                    matches!(key.as_str(), "label" | "value" | "disabled"),
                    "unknown select option property {key:?}"
                );
            }
            let raw_value = table
                .get("value")
                .unwrap_or_else(|| panic!("a select option table declares a value: {table:?}"));
            assert!(
                matches!(
                    raw_value,
                    Value::Text(_)
                        | Value::Int(_)
                        | Value::Float(_)
                        | Value::Bool(_)
                        | Value::Date(_)
                        | Value::Time(_)
                        | Value::DateTime(_)
                ),
                "a select option value is a scalar, found {raw_value:?}"
            );
            let label = match table.get("label") {
                Some(Value::Text(text)) => text.clone(),
                Some(Value::Int(number)) => number.to_string(),
                Some(Value::Float(number)) => number.to_string(),
                Some(other) => panic!("a select option label is text or a number, found {other:?}"),
                None => raw_value.display_text(),
            };
            let disabled = table.get("disabled").map(Value::as_bool).unwrap_or(false);
            SelectOption {
                label,
                value: raw_value.clone(),
                disabled,
            }
        }
        other => panic!("a select option is a scalar or a table, found {other:?}"),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Binding {
    Literal(Value),
    Path(Path),
    Expression(Expression),
}

impl Binding {
    pub fn parse_toml(value: &toml::Value) -> Self {
        match value {
            toml::Value::String(text) => {
                assert!(
                    text.starts_with('{') && text.ends_with('}') && text.len() >= 2,
                    "a binding string must be a single braced path or expression: {text:?}"
                );
                let inner = &text[1..text.len() - 1];
                if let Some(expression) = inner.trim_start().strip_prefix('=') {
                    Self::Expression(Expression::parse(expression))
                } else {
                    Self::Path(Path::parse(inner))
                }
            }
            toml::Value::Boolean(flag) => Self::Literal(Value::Bool(*flag)),
            toml::Value::Integer(number) => Self::Literal(Value::Int(*number)),
            toml::Value::Float(number) => Self::Literal(Value::Float(*number)),
            other => panic!("a binding must be a scalar or a braced path, found {other:?}"),
        }
    }

    pub fn resolve_scoped<'a>(&'a self, store: &'a Store, scope: Option<&Scope>) -> Cow<'a, Value> {
        match self {
            Self::Literal(value) => Cow::Borrowed(value),
            Self::Path(path) => resolve_value(store, path, scope),
            Self::Expression(expression) => Cow::Owned(expression.evaluate(store, scope)),
        }
    }

    pub fn dependencies(&self) -> Vec<Path> {
        match self {
            Self::Literal(_) => Vec::new(),
            Self::Path(path) => vec![path.clone()],
            Self::Expression(expression) => expression.dependencies(),
        }
    }

    pub fn dependencies_scoped(&self, scope: Option<&Scope>) -> Vec<Path> {
        match self {
            Self::Literal(_) => Vec::new(),
            Self::Path(path) => path_dependencies(path, scope),
            Self::Expression(expression) => expression.dependencies_scoped(scope),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct NodeTemplate {
    pub(crate) node: Node,
    pub(crate) children: Vec<NodeTemplate>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TableColumn {
    field: String,
    title: String,
    width: f32,
    min_width: f32,
    max_width: Option<f32>,
    sortable: bool,
    editable: bool,
    filter: Option<Path>,
    validation: Option<Validation>,
}

impl TableColumn {
    pub(crate) fn new(field: String, title: String, width: f32, sortable: bool) -> Self {
        assert!(!field.is_empty(), "a table column names a data field");
        assert!(
            width > 0.0 && width.is_finite(),
            "a table column width is a positive finite number"
        );
        let min_width = width.min(32.0);
        Self {
            field,
            title,
            width,
            min_width,
            max_width: None,
            sortable,
            editable: false,
            filter: None,
            validation: None,
        }
    }

    pub(crate) fn with_width_limits(mut self, min_width: f32, max_width: Option<f32>) -> Self {
        assert!(
            min_width > 0.0 && min_width.is_finite(),
            "a table column minimum width is a positive finite number"
        );
        if let Some(max_width) = max_width {
            assert!(
                max_width >= min_width && max_width.is_finite(),
                "a table column maximum width covers its minimum width"
            );
        }
        self.width = min_width.max(self.width);
        self.min_width = min_width;
        self.max_width = max_width;
        self
    }

    pub(crate) fn with_editable(mut self, editable: bool) -> Self {
        self.editable = editable;
        self
    }

    pub(crate) fn with_filter(mut self, filter: Option<Path>) -> Self {
        if let Some(filter) = &filter {
            assert!(
                !filter.is_empty(),
                "a filterable table column names a data path"
            );
        }
        self.filter = filter;
        self
    }

    pub(crate) fn with_validation(mut self, validation: Option<Validation>) -> Self {
        self.validation = validation;
        self
    }

    pub fn field(&self) -> &str {
        &self.field
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn width(&self) -> f32 {
        self.width
    }

    pub fn min_width(&self) -> f32 {
        self.min_width
    }

    pub fn max_width(&self) -> Option<f32> {
        self.max_width
    }

    pub fn sortable(&self) -> bool {
        self.sortable
    }

    pub fn editable(&self) -> bool {
        self.editable
    }

    pub fn filter(&self) -> Option<&Path> {
        self.filter.as_ref()
    }

    pub fn validation(&self) -> Option<&Validation> {
        self.validation.as_ref()
    }
}

#[derive(Clone, Debug)]
pub(crate) struct TableTemplates {
    header: NodeTemplate,
    row: NodeTemplate,
    cell: NodeTemplate,
}

impl TableTemplates {
    pub(crate) fn new(header: NodeTemplate, row: NodeTemplate, cell: NodeTemplate) -> Self {
        Self { header, row, cell }
    }
}

#[derive(Clone, Debug)]
pub struct TableSpec {
    columns: Vec<TableColumn>,
    header: Box<NodeTemplate>,
    row: Box<NodeTemplate>,
    cell: Box<NodeTemplate>,
    filter: Box<NodeTemplate>,
    header_height: f32,
    row_extent: f32,
    frozen_columns: usize,
    selectable: bool,
    resizable_columns: bool,
    reorderable_columns: bool,
    row_selectable: bool,
    filter_height: f32,
}

pub struct TableSpecBuilder {
    pub columns: Vec<TableColumn>,
    pub templates: TableTemplates,
    pub filter: NodeTemplate,
    pub header_height: f32,
    pub row_extent: f32,
    pub frozen_columns: usize,
    pub selectable: bool,
    pub resizable_columns: bool,
    pub reorderable_columns: bool,
    pub row_selectable: bool,
    pub filter_height: f32,
}

impl TableSpec {
    pub(crate) fn new(builder: TableSpecBuilder) -> Self {
        let TableSpecBuilder {
            columns,
            templates,
            filter,
            header_height,
            row_extent,
            frozen_columns,
            selectable,
            resizable_columns,
            reorderable_columns,
            row_selectable,
            filter_height,
        } = builder;
        let TableTemplates { header, row, cell } = templates;
        assert!(!columns.is_empty(), "a table declares at least one column");
        assert!(
            header_height > 0.0 && header_height.is_finite(),
            "a table header height is positive and finite"
        );
        assert!(
            filter_height > 0.0 && filter_height.is_finite(),
            "a table filter height is positive and finite"
        );
        assert!(
            row_extent > 0.0 && row_extent.is_finite(),
            "a table row extent is positive and finite"
        );
        assert!(
            frozen_columns <= columns.len(),
            "a table freezes at most all of its columns"
        );
        Self {
            columns,
            header: Box::new(header),
            row: Box::new(row),
            cell: Box::new(cell),
            filter: Box::new(filter),
            header_height,
            row_extent,
            frozen_columns,
            selectable,
            resizable_columns,
            reorderable_columns,
            row_selectable,
            filter_height,
        }
    }

    pub fn columns(&self) -> &[TableColumn] {
        &self.columns
    }

    pub fn header_height(&self) -> f32 {
        self.header_height
    }

    pub fn row_extent(&self) -> f32 {
        self.row_extent
    }

    pub fn frozen_columns(&self) -> usize {
        self.frozen_columns
    }

    pub fn selectable(&self) -> bool {
        self.selectable
    }

    pub fn resizable_columns(&self) -> bool {
        self.resizable_columns
    }

    pub fn reorderable_columns(&self) -> bool {
        self.reorderable_columns
    }

    pub fn row_selectable(&self) -> bool {
        self.row_selectable
    }

    pub fn filter_height(&self) -> f32 {
        self.filter_height
    }

    pub fn filterable(&self) -> bool {
        self.columns.iter().any(|column| column.filter().is_some())
    }

    pub(crate) fn header_template(&self) -> &NodeTemplate {
        &self.header
    }

    pub(crate) fn row_template(&self) -> &NodeTemplate {
        &self.row
    }

    pub(crate) fn cell_template(&self) -> &NodeTemplate {
        &self.cell
    }

    pub(crate) fn filter_template(&self) -> &NodeTemplate {
        &self.filter
    }
}

#[derive(Clone, Debug)]
pub struct TreeSpec {
    children: String,
    indent: f32,
    default_expanded: bool,
}

impl TreeSpec {
    pub(crate) fn new(children: String, indent: f32, default_expanded: bool) -> Self {
        assert!(
            !children.is_empty(),
            "a tree names the field holding its child list"
        );
        assert!(
            indent >= 0.0 && indent.is_finite(),
            "a tree indentation is a non-negative finite number"
        );
        Self {
            children,
            indent,
            default_expanded,
        }
    }

    pub fn children(&self) -> &str {
        &self.children
    }

    pub fn indent(&self) -> f32 {
        self.indent
    }

    pub fn default_expanded(&self) -> bool {
        self.default_expanded
    }
}

#[derive(Clone, Debug)]
struct ListSpec {
    source: Path,
    extent: Option<f32>,
    columns: Option<usize>,
    key: Option<String>,
    template: Option<Box<NodeTemplate>>,
    table: Option<Box<TableSpec>>,
    tree: Option<Box<TreeSpec>>,
}

#[derive(Clone, Debug, Default)]
struct RangeSpec {
    value: Option<Binding>,
    min: Option<Binding>,
    max: Option<Binding>,
    step: Option<Binding>,
    jump: Option<Binding>,
}

impl RangeSpec {
    fn bindings(&self) -> impl Iterator<Item = &Binding> {
        [&self.value, &self.min, &self.max, &self.step, &self.jump]
            .into_iter()
            .flatten()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct NodeRelations {
    pub labelled_by: Vec<String>,
    pub described_by: Vec<String>,
    pub controls: Vec<String>,
    pub owns: Vec<String>,
    pub active_descendant: Option<String>,
    pub error_message: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NodeEvent {
    Click,
    Change,
    Drop,
    Reorder,
    Focus,
    Blur,
    Hover,
    Leave,
    Scroll,
    Submit,
    PointerDown,
    PointerMove,
    PointerUp,
    PointerCancel,
    Pinch,
    Rotate,
    Pan,
    DoubleTap,
    KeyDown,
    KeyUp,
    AnimationEnd,
}

impl NodeEvent {
    pub const ALL: [Self; 21] = [
        Self::Click,
        Self::Change,
        Self::Drop,
        Self::Reorder,
        Self::Focus,
        Self::Blur,
        Self::Hover,
        Self::Leave,
        Self::Scroll,
        Self::Submit,
        Self::PointerDown,
        Self::PointerMove,
        Self::PointerUp,
        Self::PointerCancel,
        Self::Pinch,
        Self::Rotate,
        Self::Pan,
        Self::DoubleTap,
        Self::KeyDown,
        Self::KeyUp,
        Self::AnimationEnd,
    ];

    pub fn property(self) -> &'static str {
        match self {
            Self::Click => "on_click",
            Self::Change => "on_change",
            Self::Drop => "on_drop",
            Self::Reorder => "on_reorder",
            Self::Focus => "on_focus",
            Self::Blur => "on_blur",
            Self::Hover => "on_hover",
            Self::Leave => "on_leave",
            Self::Scroll => "on_scroll",
            Self::Submit => "on_submit",
            Self::PointerDown => "on_pointer_down",
            Self::PointerMove => "on_pointer_move",
            Self::PointerUp => "on_pointer_up",
            Self::PointerCancel => "on_pointer_cancel",
            Self::Pinch => "on_pinch",
            Self::Rotate => "on_rotate",
            Self::Pan => "on_pan",
            Self::DoubleTap => "on_double_tap",
            Self::KeyDown => "on_key_down",
            Self::KeyUp => "on_key_up",
            Self::AnimationEnd => "on_animation_end",
        }
    }

    pub fn event_type(self) -> &'static str {
        match self {
            Self::Click => "click",
            Self::Change => "change",
            Self::Drop => "drop",
            Self::Reorder => "reorder",
            Self::Focus => "focus",
            Self::Blur => "blur",
            Self::Hover => "hover",
            Self::Leave => "leave",
            Self::Scroll => "scroll",
            Self::Submit => "submit",
            Self::PointerDown => "pointer_down",
            Self::PointerMove => "pointer_move",
            Self::PointerUp => "pointer_up",
            Self::PointerCancel => "pointer_cancel",
            Self::Pinch => "pinch",
            Self::Rotate => "rotate",
            Self::Pan => "pan",
            Self::DoubleTap => "double_tap",
            Self::KeyDown => "key_down",
            Self::KeyUp => "key_up",
            Self::AnimationEnd => "animation_end",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Node {
    name: Option<String>,
    parent: Option<NodeId>,
    children: Vec<NodeId>,
    semantic_mode: SemanticMode,
    kind: NodeKind,
    text: Vec<TextSpan>,
    label: Option<Template>,
    description: Option<Template>,
    href: Option<Template>,
    placeholder: Option<Template>,
    tooltip: Option<Template>,
    relations: NodeRelations,
    visible: Binding,
    disabled: Binding,
    checked: Option<Binding>,
    selected: Option<Binding>,
    expanded: Option<Binding>,
    multiselectable: bool,
    sort: Option<Template>,
    required: bool,
    read_only: Binding,
    live: LiveRegion,
    spellcheck: bool,
    validation: Option<Validation>,
    focusable: bool,
    tab_index: Option<i32>,
    autofocus: bool,
    role: Option<Role>,
    style: Style,
    text_mask: TextStyleMask,
    visibility_explicit: bool,
    pointer_events_explicit: bool,
    style_bindings: Vec<StyleBinding>,
    variable_bindings: Vec<VariableBinding>,
    states: StateStyles,
    variants: BTreeMap<String, StyleLayer>,
    transition: Transition,
    transition_discrete: bool,
    starting_style: Option<StyleLayer>,
    animation: Option<String>,
    scope: Option<Scope>,
    list: Option<ListSpec>,
    handlers: HashMap<NodeEvent, String>,
    reorderable: bool,
    keymap: HashMap<KeyChord, String>,
    window_action: WindowAction,
    drop_target: bool,
    modal: bool,
    drag_source: Option<DragSourceSpec>,
    popover: Option<PopoverSpec>,
    menu: Option<String>,
    context_menu: Option<String>,
    has_popup: bool,
    popup_for: Option<NodeId>,
    access_key: Option<String>,
    keyboard_shortcut: Option<String>,
    range: RangeSpec,
    select: Option<Binding>,
    week_start: Weekday,
}

impl Node {
    pub fn new_container(name: Option<String>) -> Self {
        Self {
            name,
            parent: None,
            children: Vec::new(),
            semantic_mode: SemanticMode::Normal,
            kind: NodeKind::Container,
            text: Vec::new(),
            label: None,
            description: None,
            href: None,
            placeholder: None,
            tooltip: None,
            relations: NodeRelations::default(),
            visible: Binding::Literal(Value::Bool(true)),
            disabled: Binding::Literal(Value::Bool(false)),
            checked: None,
            selected: None,
            expanded: None,
            multiselectable: false,
            sort: None,
            required: false,
            read_only: Binding::Literal(Value::Bool(false)),
            live: LiveRegion::Off,
            spellcheck: false,
            validation: None,
            focusable: false,
            tab_index: None,
            autofocus: false,
            role: None,
            style: Style::default(),
            text_mask: TextStyleMask::explicit(),
            visibility_explicit: true,
            pointer_events_explicit: true,
            style_bindings: Vec::new(),
            variable_bindings: Vec::new(),
            states: StateStyles::default(),
            variants: BTreeMap::new(),
            transition: Transition::Instant,
            transition_discrete: false,
            starting_style: None,
            animation: None,
            scope: None,
            list: None,
            handlers: HashMap::new(),
            reorderable: false,
            keymap: HashMap::new(),
            window_action: WindowAction::None,
            drop_target: false,
            modal: false,
            drag_source: None,
            popover: None,
            menu: None,
            context_menu: None,
            has_popup: false,
            popup_for: None,
            access_key: None,
            keyboard_shortcut: None,
            range: RangeSpec::default(),
            select: None,
            week_start: Weekday::Monday,
        }
    }

    pub fn new_text(name: Option<String>, text: Template) -> Self {
        let mut node = Self::new_container(name);
        node.kind = NodeKind::Text;
        node.text = vec![TextSpan::new(text)];
        node
    }

    pub fn with_style(mut self, style: Style) -> Self {
        self.style = style;
        self.text_mask = TextStyleMask::explicit();
        self.visibility_explicit = true;
        self.pointer_events_explicit = true;
        self.style_bindings.clear();
        self.variable_bindings.clear();
        self
    }

    pub fn with_base_layer(mut self, layer: StyleLayer) -> Self {
        let mut style = Style::default();
        layer.patch.apply(&mut style);
        if let Some(variables) = &layer.patch.variables {
            for (name, value) in variables {
                style.variables.insert(name.clone(), value.clone());
            }
        }
        self.style = style;
        self.text_mask = TextStyleMask::from_patch(&layer.patch);
        self.visibility_explicit = layer.patch.visibility.is_some();
        self.pointer_events_explicit = layer.patch.pointer_events.is_some();
        self.style_bindings = layer.bindings;
        self.variable_bindings = layer.variable_bindings;
        self
    }

    pub fn with_style_bindings(mut self, bindings: Vec<StyleBinding>) -> Self {
        self.style_bindings = bindings;
        self
    }

    pub fn with_variable_bindings(mut self, bindings: Vec<VariableBinding>) -> Self {
        self.variable_bindings = bindings;
        self
    }

    pub fn with_states(mut self, states: StateStyles) -> Self {
        self.states = states;
        self
    }

    pub fn with_variants(mut self, variants: BTreeMap<String, StyleLayer>) -> Self {
        self.variants = variants;
        self
    }

    pub fn with_transition(mut self, transition: Transition) -> Self {
        self.transition = transition;
        self
    }

    pub fn with_transition_discrete(mut self, allow: bool) -> Self {
        self.transition_discrete = allow;
        self
    }

    pub fn with_starting_style(mut self, style: Option<StyleLayer>) -> Self {
        self.starting_style = style;
        self
    }

    pub fn with_animation(mut self, animation: Option<String>) -> Self {
        self.animation = animation;
        self
    }

    pub fn with_description(mut self, description: Option<Template>) -> Self {
        self.description = description;
        self
    }

    pub fn with_href(mut self, href: Option<Template>) -> Self {
        self.href = href;
        self
    }

    pub fn href(&self) -> Option<&Template> {
        self.href.as_ref()
    }

    pub fn with_placeholder(mut self, placeholder: Option<Template>) -> Self {
        self.placeholder = placeholder;
        self
    }

    pub fn with_tooltip(mut self, tooltip: Option<Template>) -> Self {
        self.tooltip = tooltip;
        self
    }

    pub(crate) fn with_relations(mut self, relations: NodeRelations) -> Self {
        self.relations = relations;
        self
    }

    pub fn labelled_by(&self) -> &[String] {
        &self.relations.labelled_by
    }

    pub fn described_by(&self) -> &[String] {
        &self.relations.described_by
    }

    pub fn controls(&self) -> &[String] {
        &self.relations.controls
    }

    pub fn owns(&self) -> &[String] {
        &self.relations.owns
    }

    pub fn active_descendant(&self) -> Option<&str> {
        self.relations.active_descendant.as_deref()
    }

    pub fn error_message(&self) -> Option<&str> {
        self.relations.error_message.as_deref()
    }

    pub fn with_checked(mut self, checked: Option<Binding>) -> Self {
        self.checked = checked;
        self
    }

    pub fn with_selected(mut self, selected: Option<Binding>) -> Self {
        self.selected = selected;
        self
    }

    pub fn with_expanded(mut self, expanded: Option<Binding>) -> Self {
        self.expanded = expanded;
        self
    }

    pub fn with_multiselectable(mut self, multiselectable: bool) -> Self {
        self.multiselectable = multiselectable;
        self
    }

    pub fn with_sort(mut self, sort: Option<Template>) -> Self {
        self.sort = sort;
        self
    }

    pub fn with_required(mut self, required: bool) -> Self {
        self.required = required;
        self
    }

    pub fn with_read_only(mut self, read_only: bool) -> Self {
        self.read_only = Binding::Literal(Value::Bool(read_only));
        self
    }

    pub(crate) fn with_read_only_binding(mut self, read_only: Binding) -> Self {
        self.read_only = read_only;
        self
    }

    pub fn with_live(mut self, live: LiveRegion) -> Self {
        self.live = live;
        self
    }

    pub fn with_spellcheck(mut self, spellcheck: bool) -> Self {
        self.spellcheck = spellcheck;
        self
    }

    pub fn spellcheck(&self) -> bool {
        self.spellcheck
    }

    pub fn with_visible(mut self, visible: Binding) -> Self {
        self.visible = visible;
        self
    }

    pub fn with_disabled(mut self, disabled: Binding) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn with_validation(mut self, validation: Option<Validation>) -> Self {
        self.validation = validation;
        self
    }

    pub fn with_focusable(mut self, focusable: bool) -> Self {
        self.focusable = focusable;
        self
    }

    pub fn with_role(mut self, role: Option<Role>) -> Self {
        if role.is_some_and(Role::is_text_input) {
            assert!(
                self.kind == NodeKind::Text,
                "a text_input role requires a text node"
            );
            assert!(
                self.text.len() == 1
                    && self.text[0].text.single_binding().is_some()
                    && self.text[0].style.is_empty()
                    && self.text[0].bindings.is_empty(),
                "a text_input text must bind a single data path without span styling"
            );
        }
        if role.is_some_and(Role::is_temporal_input) {
            assert!(
                self.kind == NodeKind::Text,
                "a temporal input role requires a text node"
            );
        }
        self.role = role;
        self
    }

    pub fn with_label(mut self, label: Option<Template>) -> Self {
        self.label = label;
        self
    }

    pub fn with_spans(mut self, spans: Vec<TextSpan>) -> Self {
        assert!(
            self.kind == NodeKind::Text && !spans.is_empty(),
            "a text node carries at least one text span"
        );
        self.text = spans;
        self
    }

    pub(crate) fn with_list(
        mut self,
        source: Path,
        extent: Option<f32>,
        columns: Option<usize>,
        key: Option<String>,
        template: NodeTemplate,
    ) -> Self {
        assert!(
            self.kind == NodeKind::Container,
            "only a container node can declare for_each"
        );
        if let Some(extent) = extent {
            assert!(
                extent > 0.0 && extent.is_finite(),
                "a list item_extent is a positive finite number"
            );
        }
        if let Some(columns) = columns {
            assert!(columns > 0, "a list column count is positive");
            assert!(
                extent.is_some(),
                "a virtualized grid list requires item_extent"
            );
            assert_eq!(
                self.style.direction,
                crate::style::Direction::Column,
                "a virtualized grid list scrolls vertically"
            );
        }
        if let Some(key) = &key {
            assert!(!key.is_empty(), "a list item_key names a non-empty field");
        }
        self.list = Some(ListSpec {
            source,
            extent,
            columns,
            key,
            template: Some(Box::new(template)),
            table: None,
            tree: None,
        });
        self
    }

    pub(crate) fn with_tree(
        mut self,
        source: Path,
        extent: f32,
        key: Option<String>,
        tree: TreeSpec,
        template: NodeTemplate,
    ) -> Self {
        assert!(
            self.kind == NodeKind::Container,
            "only a container node can declare a tree"
        );
        assert!(
            extent > 0.0 && extent.is_finite(),
            "a virtualized tree item extent is a positive finite number"
        );
        if let Some(key) = &key {
            assert!(!key.is_empty(), "a tree item_key names a non-empty field");
        }
        if self.role.is_none() {
            self.role = Some(Role::Tree);
        }
        assert!(
            self.role == Some(Role::Tree),
            "a tree carries the tree role"
        );
        self.list = Some(ListSpec {
            source,
            extent: Some(extent),
            columns: None,
            key,
            template: Some(Box::new(template)),
            table: None,
            tree: Some(Box::new(tree)),
        });
        self
    }

    pub(crate) fn with_table(
        mut self,
        source: Path,
        row_extent: f32,
        key: Option<String>,
        table: TableSpec,
    ) -> Self {
        assert!(
            self.kind == NodeKind::Container,
            "only a container node can declare a table"
        );
        assert!(
            row_extent > 0.0 && row_extent.is_finite(),
            "a table row extent is a positive finite number"
        );
        if let Some(key) = &key {
            assert!(!key.is_empty(), "a table item_key names a non-empty field");
        }
        if self.role.is_none() {
            self.role = Some(Role::Table);
        }
        assert!(
            self.role == Some(Role::Table),
            "a table list carries the table role"
        );
        self.list = Some(ListSpec {
            source,
            extent: Some(row_extent),
            columns: None,
            key,
            template: None,
            table: Some(Box::new(table)),
            tree: None,
        });
        self
    }

    pub(crate) fn with_handler(mut self, event: NodeEvent, action: Option<String>) -> Self {
        match action {
            Some(action) => {
                assert!(
                    !action.is_empty(),
                    "the {} handler names an action",
                    event.property()
                );
                self.handlers.insert(event, action);
            }
            None => {
                self.handlers.remove(&event);
            }
        }
        self
    }

    pub(crate) fn with_reorderable(mut self, reorderable: bool) -> Self {
        self.reorderable = reorderable;
        self
    }

    pub(crate) fn with_window_action(mut self, action: WindowAction) -> Self {
        self.window_action = action;
        self
    }

    pub(crate) fn with_drop_target(mut self, drop_target: bool) -> Self {
        self.drop_target = drop_target;
        self
    }

    pub(crate) fn with_modal(mut self, modal: bool) -> Self {
        self.modal = modal;
        self
    }

    pub(crate) fn with_drag_source(mut self, drag_source: Option<DragSourceSpec>) -> Self {
        self.drag_source = drag_source;
        self
    }

    pub(crate) fn with_popover(mut self, popover: Option<PopoverSpec>) -> Self {
        self.popover = popover;
        self
    }

    pub(crate) fn with_keymap(mut self, keymap: HashMap<KeyChord, String>) -> Self {
        self.keymap = keymap;
        self
    }

    pub(crate) fn with_menu(mut self, menu: Option<String>) -> Self {
        self.menu = menu;
        self
    }

    pub(crate) fn with_context_menu(mut self, menu: Option<String>) -> Self {
        self.context_menu = menu;
        self
    }

    pub(crate) fn with_range(
        mut self,
        value: Option<Binding>,
        min: Option<Binding>,
        max: Option<Binding>,
        step: Option<Binding>,
        jump: Option<Binding>,
    ) -> Self {
        self.range = RangeSpec {
            value,
            min,
            max,
            step,
            jump,
        };
        if self.role.is_some_and(Role::is_temporal_input) {
            assert!(
                matches!(self.range.value, Some(Binding::Path(_))),
                "a temporal input binds value to a data path"
            );
            assert!(
                self.range.step.is_none() && self.range.jump.is_none(),
                "a temporal input has no numeric step or jump"
            );
            let allowed = match self.role {
                Some(Role::DateInput) => {
                    matches!(
                        self.range.min.as_ref(),
                        None | Some(Binding::Path(_) | Binding::Literal(Value::Date(_)))
                    )
                }
                Some(Role::TimeInput) => {
                    matches!(
                        self.range.min.as_ref(),
                        None | Some(Binding::Path(_) | Binding::Literal(Value::Time(_)))
                    )
                }
                Some(Role::DateTimeInput) => {
                    matches!(
                        self.range.min.as_ref(),
                        None | Some(Binding::Path(_) | Binding::Literal(Value::DateTime(_)))
                    )
                }
                _ => unreachable!("the node role is a temporal input"),
            };
            assert!(
                allowed,
                "a temporal input lower bound matches its value kind"
            );
            let allowed_max = match self.role {
                Some(Role::DateInput) => {
                    matches!(
                        self.range.max.as_ref(),
                        None | Some(Binding::Path(_) | Binding::Literal(Value::Date(_)))
                    )
                }
                Some(Role::TimeInput) => {
                    matches!(
                        self.range.max.as_ref(),
                        None | Some(Binding::Path(_) | Binding::Literal(Value::Time(_)))
                    )
                }
                Some(Role::DateTimeInput) => {
                    matches!(
                        self.range.max.as_ref(),
                        None | Some(Binding::Path(_) | Binding::Literal(Value::DateTime(_)))
                    )
                }
                _ => unreachable!("the node role is a temporal input"),
            };
            assert!(
                allowed_max,
                "a temporal input upper bound matches its value kind"
            );
        }
        self
    }

    pub(crate) fn with_week_start(mut self, week_start: Weekday) -> Self {
        self.week_start = week_start;
        self
    }

    pub fn week_start(&self) -> Weekday {
        self.week_start
    }

    pub(crate) fn with_select(mut self, select: Option<Binding>) -> Self {
        if let Some(binding) = &select {
            assert!(
                self.role == Some(Role::Select),
                "select options require the select role"
            );
            assert!(
                matches!(binding, Binding::Path(_) | Binding::Literal(Value::List(_))),
                "select options bind a data path or a literal option list"
            );
        }
        self.select = select;
        self
    }

    pub fn with_has_popup(mut self, has_popup: bool) -> Self {
        self.has_popup = has_popup;
        self
    }

    pub fn with_popup_for(mut self, popup_for: Option<NodeId>) -> Self {
        self.popup_for = popup_for;
        self
    }

    pub fn with_access_key(mut self, access_key: Option<String>) -> Self {
        self.access_key = access_key;
        self
    }

    pub fn with_tab_index(mut self, tab_index: Option<i32>) -> Self {
        self.tab_index = tab_index;
        self
    }

    pub fn with_autofocus(mut self, autofocus: bool) -> Self {
        self.autofocus = autofocus;
        self
    }

    pub fn with_keyboard_shortcut(mut self, keyboard_shortcut: Option<String>) -> Self {
        self.keyboard_shortcut = keyboard_shortcut;
        self
    }

    pub(crate) fn attach(&mut self, parent: NodeId) {
        assert!(self.parent.is_none(), "a detached node receives a parent");
        self.parent = Some(parent);
    }

    pub(crate) fn detach(&mut self) {
        assert!(self.parent.is_some(), "a detached node has a parent");
        self.parent = None;
    }

    pub(crate) fn push_child(&mut self, child: NodeId) {
        self.children.push(child);
    }

    pub(crate) fn set_children(&mut self, children: Vec<NodeId>) {
        self.children = children;
    }

    pub(crate) fn remove_child(&mut self, child: NodeId) {
        let index = self
            .children
            .iter()
            .position(|candidate| *candidate == child)
            .expect("the removed child is listed by its parent");
        self.children.remove(index);
    }

    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    pub fn parent(&self) -> Option<NodeId> {
        self.parent
    }

    pub fn children(&self) -> &[NodeId] {
        &self.children
    }

    pub fn with_semantic_mode(mut self, mode: SemanticMode) -> Self {
        self.semantic_mode = mode;
        self
    }

    pub fn semantic_mode(&self) -> SemanticMode {
        self.semantic_mode
    }

    pub fn kind(&self) -> NodeKind {
        self.kind
    }

    pub fn text(&self) -> Option<&Template> {
        (self.text.len() == 1).then(|| &self.text[0].text)
    }

    pub fn spans(&self) -> &[TextSpan] {
        &self.text
    }

    pub fn label(&self) -> Option<&Template> {
        self.label.as_ref()
    }

    pub fn visible(&self) -> &Binding {
        &self.visible
    }

    pub fn disabled(&self) -> &Binding {
        &self.disabled
    }

    pub fn validation(&self) -> Option<&Validation> {
        self.validation.as_ref()
    }

    pub fn focusable(&self) -> bool {
        self.focusable || (self.role() == Role::Link && self.href.is_some())
    }

    pub fn tab_index(&self) -> Option<i32> {
        self.tab_index
    }

    pub fn autofocus(&self) -> bool {
        self.autofocus
    }

    pub fn role(&self) -> Role {
        self.role.unwrap_or(match self.kind {
            NodeKind::Container => Role::Generic,
            NodeKind::Text => Role::Label,
        })
    }

    pub fn style(&self) -> &Style {
        &self.style
    }

    pub fn style_bindings(&self) -> &[StyleBinding] {
        &self.style_bindings
    }

    pub fn states(&self) -> &StateStyles {
        &self.states
    }

    pub fn variants(&self) -> &BTreeMap<String, StyleLayer> {
        &self.variants
    }

    pub fn has_variants(&self) -> bool {
        !self.variants.is_empty()
    }

    pub fn transition(&self) -> Transition {
        self.transition
    }

    pub fn transition_discrete(&self) -> bool {
        self.transition_discrete
    }

    pub fn starting_style(&self) -> Option<&StyleLayer> {
        self.starting_style.as_ref()
    }

    pub fn resolve_starting_style(
        &self,
        store: &Store,
        style: &Style,
        scheme: crate::theme::ColorScheme,
    ) -> Style {
        let mut starting = style.clone();
        if let Some(layer) = &self.starting_style {
            crate::parse::apply_style_layer(&mut starting, layer, store, self.scope.as_ref());
        }
        starting.resolve_color_scheme(scheme);
        starting
    }

    pub fn animation(&self) -> Option<&str> {
        self.animation.as_deref()
    }

    pub fn live(&self) -> LiveRegion {
        self.live
    }

    pub fn scope(&self) -> Option<&Scope> {
        self.scope.as_ref()
    }

    pub fn list_source(&self) -> Option<&Path> {
        self.list.as_ref().map(|list| &list.source)
    }

    pub fn list_extent(&self) -> Option<f32> {
        self.list.as_ref().and_then(|list| list.extent)
    }

    pub fn list_columns(&self) -> Option<usize> {
        self.list.as_ref().and_then(|list| list.columns)
    }

    pub fn list_key(&self) -> Option<&str> {
        self.list.as_ref().and_then(|list| list.key.as_deref())
    }

    pub(crate) fn list_template(&self) -> Option<&NodeTemplate> {
        self.list.as_ref().and_then(|list| list.template.as_deref())
    }

    pub fn table(&self) -> Option<&TableSpec> {
        self.list.as_ref().and_then(|list| list.table.as_deref())
    }

    pub(crate) fn list_table(&self) -> Option<&TableSpec> {
        self.list.as_ref().and_then(|list| list.table.as_deref())
    }

    pub fn tree(&self) -> Option<&TreeSpec> {
        self.list.as_ref().and_then(|list| list.tree.as_deref())
    }

    pub(crate) fn list_tree(&self) -> Option<&TreeSpec> {
        self.list.as_ref().and_then(|list| list.tree.as_deref())
    }

    pub fn list_expanded_binding(&self) -> Option<&Binding> {
        self.list
            .as_ref()?
            .template
            .as_ref()?
            .node
            .expanded_binding()
    }

    pub fn handler(&self, event: NodeEvent) -> Option<&str> {
        self.handlers.get(&event).map(String::as_str)
    }

    pub fn on_click(&self) -> Option<&str> {
        self.handler(NodeEvent::Click)
    }

    pub fn on_drop(&self) -> Option<&str> {
        self.handler(NodeEvent::Drop)
    }

    pub fn on_reorder(&self) -> Option<&str> {
        self.handler(NodeEvent::Reorder)
    }

    pub fn reorderable(&self) -> bool {
        self.reorderable
    }

    pub fn window_action(&self) -> WindowAction {
        self.window_action
    }

    pub fn drop_target(&self) -> bool {
        self.drop_target
    }

    pub fn modal(&self) -> bool {
        self.modal
    }

    pub fn drag_source(&self) -> Option<&DragSourceSpec> {
        self.drag_source.as_ref()
    }

    pub fn popover(&self) -> Option<&PopoverSpec> {
        self.popover.as_ref()
    }

    pub fn keymap(&self) -> &HashMap<KeyChord, String> {
        &self.keymap
    }

    pub fn menu(&self) -> Option<&str> {
        self.menu.as_deref()
    }

    pub fn context_menu(&self) -> Option<&str> {
        self.context_menu.as_deref()
    }

    pub fn checked_binding(&self) -> Option<&Binding> {
        self.checked.as_ref()
    }

    pub fn value_binding(&self) -> Option<&Binding> {
        self.range.value.as_ref()
    }

    pub fn select_options(&self) -> Option<&Binding> {
        self.select.as_ref()
    }

    pub fn on_change(&self) -> Option<&str> {
        self.handler(NodeEvent::Change)
    }

    pub fn has_popup(&self) -> bool {
        self.has_popup
    }

    pub fn popup_for(&self) -> Option<NodeId> {
        self.popup_for
    }

    pub fn access_key(&self) -> Option<&str> {
        self.access_key.as_deref()
    }

    pub fn keyboard_shortcut(&self) -> Option<&str> {
        self.keyboard_shortcut.as_deref()
    }

    pub fn multiselectable(&self) -> bool {
        self.multiselectable
    }

    pub fn selected_binding(&self) -> Option<&Binding> {
        self.selected.as_ref()
    }

    pub fn expanded_binding(&self) -> Option<&Binding> {
        self.expanded.as_ref()
    }

    pub fn sort(&self) -> Option<&Template> {
        self.sort.as_ref()
    }

    pub fn resolve_style(&self, store: &Store, scope: Option<&Scope>, flags: StateFlags) -> Style {
        self.resolve_style_with_parent(store, scope, flags, &[], None)
    }

    pub fn resolve_style_with(
        &self,
        store: &Store,
        scope: Option<&Scope>,
        flags: StateFlags,
        active_variants: &[String],
    ) -> Style {
        self.resolve_style_with_parent(store, scope, flags, active_variants, None)
    }

    pub fn resolve_style_with_parent(
        &self,
        store: &Store,
        scope: Option<&Scope>,
        flags: StateFlags,
        active_variants: &[String],
        parent: Option<(&Style, f32)>,
    ) -> Style {
        let inherited =
            parent.map(|(parent_style, parent_zoom)| parent_style.inherited_view(parent_zoom));
        let own_text = self.style.text.clone();
        let mut raw_variables: BTreeMap<String, Value> = inherited
            .as_ref()
            .map(|view| view.variables.clone())
            .unwrap_or_default();
        for (name, value) in &self.style.variables {
            raw_variables.insert(name.clone(), value.clone());
        }
        for variable in &self.variable_bindings {
            let value = variable.binding.resolve_scoped(store, scope).into_owned();
            raw_variables.insert(variable.name.clone(), value);
        }
        let mut layers: Vec<&StyleLayer> = Vec::new();
        for (name, layer) in &self.variants {
            if active_variants
                .binary_search_by(|candidate| candidate.as_str().cmp(name.as_str()))
                .is_ok()
            {
                layers.push(layer);
            }
        }
        if flags.disabled {
            if let Some(layer) = &self.states.disabled {
                layers.push(layer);
            }
        } else {
            if flags.invalid
                && let Some(layer) = &self.states.invalid
            {
                layers.push(layer);
            }
            if flags.hovered
                && let Some(layer) = &self.states.hover
            {
                layers.push(layer);
            }
            if flags.dragover
                && let Some(layer) = &self.states.dragover
            {
                layers.push(layer);
            }
            if flags.active
                && let Some(layer) = &self.states.active
            {
                layers.push(layer);
            }
            if flags.focused
                && let Some(layer) = &self.states.focus
            {
                layers.push(layer);
            }
        }
        for layer in &layers {
            if let Some(variables) = &layer.patch.variables {
                for (name, value) in variables {
                    raw_variables.insert(name.clone(), value.clone());
                }
            }
            for variable in &layer.variable_bindings {
                let value = variable.binding.resolve_scoped(store, scope).into_owned();
                raw_variables.insert(variable.name.clone(), value);
            }
        }
        let variables = crate::parse::resolve_variables(&raw_variables, store);
        let mut style = self.style.clone();
        if let Some(inherited) = inherited {
            let mut text = inherited.text;
            self.text_mask.apply(&mut text, &own_text);
            text.max_lines = own_text.max_lines;
            text.overflow = own_text.overflow;
            style.text = text;
            if !self.visibility_explicit {
                style.visibility = inherited.visibility;
            }
            if !self.pointer_events_explicit {
                style.pointer_events = inherited.pointer_events;
            }
        }
        style.variables = variables.clone();
        crate::parse::apply_style_bindings(&mut style, &self.style_bindings, store, scope);
        for layer in &layers {
            layer.patch.apply(&mut style);
            crate::parse::apply_style_bindings(&mut style, &layer.bindings, store, scope);
        }
        style.variables = variables;
        style
    }

    pub fn resolve(&self, store: &Store) -> ResolvedNode {
        self.resolve_with_flags(store, StateFlags::default())
    }

    pub fn resolve_with_flags(&self, store: &Store, flags: StateFlags) -> ResolvedNode {
        self.resolve_with_flags_and_variants(store, flags, &[])
    }

    pub fn resolve_with_flags_and_variants(
        &self,
        store: &Store,
        flags: StateFlags,
        active_variants: &[String],
    ) -> ResolvedNode {
        self.resolve_with_flags_and_variants_inherited(store, flags, active_variants, None)
    }

    pub fn resolve_with_flags_and_variants_inherited(
        &self,
        store: &Store,
        mut flags: StateFlags,
        active_variants: &[String],
        parent: Option<(&Style, f32)>,
    ) -> ResolvedNode {
        let scope = self.scope.as_ref();
        let visible = self.visible.resolve_scoped(store, scope).as_bool();
        let disabled = self.disabled.resolve_scoped(store, scope).as_bool();
        let mut text = String::new();
        let mut pending: Vec<PendingSpan> = Vec::new();
        let mut document = None;
        for span in &self.text {
            let bound_value = span
                .text
                .single_binding()
                .map(|path| resolve_value(store, path, scope));
            let rich = bound_value.as_ref().and_then(|value| match &**value {
                Value::RichText(rich) => Some(rich),
                _ => None,
            });
            let bound_document = match bound_value.as_deref() {
                Some(Value::RichDocument(bound)) => Some(bound),
                _ => None,
            };
            if let Some(bound) = bound_document {
                assert!(
                    document.is_none() && self.text.len() == 1 && self.text[0].style.is_empty(),
                    "a rich document binds a single unstyled text span"
                );
                let bound = bound.clone();
                text.push_str(&bound.plain_text());
                document = Some(bound);
                continue;
            }
            if let Some(rich) = rich {
                text.push_str(rich.text());
                pending.push(PendingSpan::Rich {
                    rich: rich.clone(),
                    style: span.style.clone(),
                    bindings: span.bindings.clone(),
                });
                continue;
            }
            let content = span.text.resolve_scoped(store, scope);
            text.push_str(&content);
            pending.push(PendingSpan::Plain {
                content,
                style: span.style.clone(),
                bindings: span.bindings.clone(),
            });
        }
        let mut text = (!self.text.is_empty()).then_some(text);
        let role = self.role();
        assert!(
            !role.is_password() || document.is_none(),
            "a password input binds plain text"
        );
        let label = self
            .label
            .as_ref()
            .map(|template| template.resolve_scoped(store, scope));
        let description = self
            .description
            .as_ref()
            .map(|template| template.resolve_scoped(store, scope));
        let href = self
            .href
            .as_ref()
            .map(|template| template.resolve_scoped(store, scope));
        let placeholder = self
            .placeholder
            .as_ref()
            .map(|template| template.resolve_scoped(store, scope));
        let tooltip = self
            .tooltip
            .as_ref()
            .map(|template| template.resolve_scoped(store, scope));
        let numeric = role
            .is_range()
            .then(|| self.resolve_numeric(role, store, scope));
        let checked = match &self.checked {
            Some(binding) => Some(binding.resolve_scoped(store, scope).as_bool()),
            None => role.is_toggle().then_some(false),
        };
        let select = self
            .select
            .as_ref()
            .map(|options| self.resolve_select(options, store, scope));
        if let Some(resolved) = &select {
            let shown = if resolved.display().is_empty() {
                placeholder.clone().unwrap_or_default()
            } else {
                resolved.display().to_string()
            };
            text = Some(shown);
            pending.clear();
        }
        let date = role
            .is_date_input()
            .then(|| self.resolve_date(store, scope));
        let time = (role == Role::TimeInput).then(|| self.resolve_time(store, scope));
        let datetime = (role == Role::DateTimeInput).then(|| self.resolve_datetime(store, scope));
        for display in [
            date.as_ref().map(ResolvedDate::display),
            time.as_ref().map(ResolvedTime::display),
            datetime.as_ref().map(ResolvedDateTime::display),
        ]
        .into_iter()
        .flatten()
        {
            let shown = if display.is_empty() {
                placeholder.clone().unwrap_or_default()
            } else {
                display.to_string()
            };
            text = Some(shown);
            pending.clear();
        }
        let selected = self
            .selected
            .as_ref()
            .map(|binding| binding.resolve_scoped(store, scope).as_bool());
        let expanded = self
            .expanded
            .as_ref()
            .map(|binding| binding.resolve_scoped(store, scope).as_bool());
        let sort_direction = self.sort.as_ref().map(|template| {
            let text = template.resolve_scoped(store, scope);
            SortDirection::parse(&text)
                .unwrap_or_else(|| panic!("sort direction {text:?} names a sorted state"))
        });
        let read_only = self.read_only.resolve_scoped(store, scope).as_bool();
        let validation_error = if let Some(resolved) = &date {
            let mut error = self.validate(resolved.display(), store);
            if error.is_none()
                && let (Some(value), Some(min)) = (resolved.value(), resolved.min())
                && value < min
            {
                error = Some(
                    store
                        .localizer()
                        .message(MESSAGE_VALIDATION_DATE_BEFORE_MIN),
                );
            }
            if error.is_none()
                && let (Some(value), Some(max)) = (resolved.value(), resolved.max())
                && value > max
            {
                error = Some(store.localizer().message(MESSAGE_VALIDATION_DATE_AFTER_MAX));
            }
            error
        } else if let Some(resolved) = &time {
            let mut error = self.validate(resolved.display(), store);
            if error.is_none()
                && let (Some(value), Some(min)) = (resolved.value(), resolved.min())
                && value < min
            {
                error = Some(
                    store
                        .localizer()
                        .message(MESSAGE_VALIDATION_TIME_BEFORE_MIN),
                );
            }
            if error.is_none()
                && let (Some(value), Some(max)) = (resolved.value(), resolved.max())
                && value > max
            {
                error = Some(store.localizer().message(MESSAGE_VALIDATION_TIME_AFTER_MAX));
            }
            error
        } else if let Some(resolved) = &datetime {
            let mut error = self.validate(resolved.display(), store);
            if error.is_none()
                && let (Some(value), Some(min)) = (resolved.value(), resolved.min())
                && value < min
            {
                error = Some(
                    store
                        .localizer()
                        .message(MESSAGE_VALIDATION_DATETIME_BEFORE_MIN),
                );
            }
            if error.is_none()
                && let (Some(value), Some(max)) = (resolved.value(), resolved.max())
                && value > max
            {
                error = Some(
                    store
                        .localizer()
                        .message(MESSAGE_VALIDATION_DATETIME_AFTER_MAX),
                );
            }
            error
        } else if let Some(resolved) = &select {
            self.validate(resolved.display(), store)
        } else if role.is_toggle() {
            self.validate_checked(checked.unwrap_or(false), store)
        } else {
            self.validate(text.as_deref().unwrap_or(""), store)
        };
        flags.disabled = disabled;
        flags.invalid = validation_error.is_some();
        let mut style =
            self.resolve_style_with_parent(store, scope, flags, active_variants, parent);
        if role.is_select()
            || role.is_temporal_input()
            || (role.is_text_input() && role != Role::MultilineTextInput && document.is_none())
        {
            style.text.wrap = crate::style::TextWrap::None;
            style.overflow = crate::style::Overflow::Hidden;
        }
        if self.popover.is_some() {
            style.position = Position::Fixed;
            if style.z_index.is_none() {
                style.z_index = Some(POPOVER_Z_INDEX);
            }
        }
        let mut spans = Vec::new();
        for source in pending {
            match source {
                PendingSpan::Plain {
                    content,
                    style: mut span_style,
                    bindings,
                } => {
                    for binding in &bindings {
                        let value = binding.resolve(store, scope, &style.variables);
                        let mut patch = crate::style::StylePatch::default();
                        crate::parse::apply_style_property_with_variables(
                            &mut patch,
                            binding.property(),
                            &value,
                            &style.variables,
                            store,
                        );
                        span_style.merge(patch.text_patch());
                    }
                    spans.push(ResolvedSpan {
                        text: content,
                        style: span_style,
                    });
                }
                PendingSpan::Rich {
                    rich,
                    style: mut span_style,
                    bindings,
                } => {
                    for binding in &bindings {
                        let value = binding.resolve(store, scope, &style.variables);
                        let mut patch = crate::style::StylePatch::default();
                        crate::parse::apply_style_property_with_variables(
                            &mut patch,
                            binding.property(),
                            &value,
                            &style.variables,
                            store,
                        );
                        span_style.merge(patch.text_patch());
                    }
                    spans.extend(Self::rich_resolved_spans(&rich, &span_style));
                }
            }
        }
        let zoom = style.zoom;
        let mut resolved = ResolvedNode {
            text,
            spans,
            document,
            label,
            description,
            href,
            placeholder,
            tooltip,
            checked,
            selected,
            expanded,
            multiselectable: self.multiselectable,
            sort_direction,
            required: self.required,
            read_only,
            live: self.live,
            visible,
            disabled,
            modal: self.modal,
            validation_error,
            numeric,
            row_index: None,
            column_index: None,
            row_count: None,
            column_count: None,
            level: None,
            position_in_set: None,
            size_of_set: None,
            select,
            date,
            time,
            datetime,
            style,
            effective_zoom: 1.0,
        };
        resolved.apply_zoom_factor(zoom);
        resolved
    }

    fn resolve_date(&self, store: &Store, scope: Option<&Scope>) -> ResolvedDate {
        let read = |binding: &Option<Binding>| -> Option<Date> {
            let binding = binding.as_ref()?;
            match binding.resolve_scoped(store, scope).as_ref() {
                Value::Null => None,
                Value::Date(date) => Some(*date),
                Value::DateTime(datetime) => Some(datetime.date()),
                Value::Text(text) if text.is_empty() => None,
                Value::Text(text) => Some(parse_date(text).unwrap_or_else(|| {
                    panic!("a date input binding {text:?} is an ISO calendar date")
                })),
                other => panic!("a date input binding resolves to a date, found {other:?}"),
            }
        };
        let value = read(&self.range.value);
        let min = read(&self.range.min);
        let max = read(&self.range.max);
        if let (Some(min), Some(max)) = (min, max) {
            assert!(
                min <= max,
                "a date input minimum does not exceed its maximum"
            );
        }
        ResolvedDate {
            value,
            min,
            max,
            display: value.map(format_date).unwrap_or_default(),
            week_start: self.week_start,
        }
    }

    fn resolve_time(&self, store: &Store, scope: Option<&Scope>) -> ResolvedTime {
        let read = |binding: &Option<Binding>| -> Option<Time> {
            let binding = binding.as_ref()?;
            match binding.resolve_scoped(store, scope).as_ref() {
                Value::Null => None,
                Value::Time(time) => Some(*time),
                Value::Text(text) if text.is_empty() => None,
                Value::Text(text) => Some(parse_time(text).unwrap_or_else(|| {
                    panic!("a time input binding {text:?} is an ISO clock time")
                })),
                other => panic!("a time input binding resolves to a time, found {other:?}"),
            }
        };
        let value = read(&self.range.value);
        let min = read(&self.range.min);
        let max = read(&self.range.max);
        if let (Some(min), Some(max)) = (min, max) {
            assert!(
                min <= max,
                "a time input minimum does not exceed its maximum"
            );
        }
        ResolvedTime {
            value,
            min,
            max,
            display: value.map(format_time).unwrap_or_default(),
        }
    }

    fn resolve_datetime(&self, store: &Store, scope: Option<&Scope>) -> ResolvedDateTime {
        let read = |binding: &Option<Binding>| -> Option<DateTime> {
            let binding = binding.as_ref()?;
            match binding.resolve_scoped(store, scope).as_ref() {
                Value::Null => None,
                Value::DateTime(datetime) => Some(*datetime),
                Value::Text(text) if text.is_empty() => None,
                Value::Text(text) => Some(parse_datetime(text).unwrap_or_else(|| {
                    panic!("a datetime input binding {text:?} is an ISO date and time")
                })),
                other => panic!("a datetime input binding resolves to a datetime, found {other:?}"),
            }
        };
        let value = read(&self.range.value);
        let min = read(&self.range.min);
        let max = read(&self.range.max);
        if let (Some(min), Some(max)) = (min, max) {
            assert!(
                min <= max,
                "a datetime input minimum does not exceed its maximum"
            );
        }
        ResolvedDateTime {
            value,
            min,
            max,
            display: value.map(format_datetime).unwrap_or_default(),
        }
    }

    fn resolve_select(
        &self,
        options: &Binding,
        store: &Store,
        scope: Option<&Scope>,
    ) -> ResolvedSelect {
        let resolved = options.resolve_scoped(store, scope);
        let Value::List(items) = resolved.as_ref() else {
            panic!("select options resolve to a list, found {resolved:?}");
        };
        let options: Vec<SelectOption> = items.iter().map(parse_select_option).collect();
        for (index, option) in options.iter().enumerate() {
            for other in &options[index + 1..] {
                assert!(
                    other.value != option.value,
                    "select option values are unique, found {:?} twice",
                    option.value
                );
            }
        }
        let value = match &self.range.value {
            Some(binding) => binding.resolve_scoped(store, scope).into_owned(),
            None => Value::Null,
        };
        let mut selected = Vec::new();
        if self.multiselectable {
            let values: &[Value] = match &value {
                Value::Null => &[],
                Value::List(values) => values.as_slice(),
                other => panic!("a multiselectable select binds a list value, found {other:?}"),
            };
            for item in values {
                let index = options
                    .iter()
                    .position(|option| option.value == *item)
                    .unwrap_or_else(|| panic!("select value {item:?} names a listed option"));
                selected.push(index);
            }
            selected.sort_unstable();
            selected.dedup();
        } else if !matches!(value, Value::Null)
            && let Some(index) = options.iter().position(|option| option.value == value)
        {
            selected.push(index);
        }
        let display = selected
            .iter()
            .map(|index| options[*index].label.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        ResolvedSelect {
            options,
            value,
            selected,
            display,
        }
    }

    fn validate_checked(&self, checked: bool, store: &Store) -> Option<String> {
        self.validation
            .as_ref()
            .and_then(|validation| validation.validate_checked(checked, store.localizer()))
    }

    fn resolve_numeric(&self, role: Role, store: &Store, scope: Option<&Scope>) -> NumericValue {
        let read = |binding: &Option<Binding>| {
            binding
                .as_ref()
                .map(|binding| binding.resolve_scoped(store, scope).as_float())
        };
        let (min_default, max_default, step_default, jump_default) = match role {
            Role::Progress | Role::Meter => (0.0, 1.0, 0.01, 0.1),
            _ => (0.0, 100.0, 1.0, 10.0),
        };
        let min = read(&self.range.min).unwrap_or(min_default);
        let max = read(&self.range.max).unwrap_or(max_default);
        let step = read(&self.range.step).unwrap_or(step_default);
        let jump = read(&self.range.jump).unwrap_or(jump_default);
        let value = read(&self.range.value).unwrap_or(min);
        NumericValue::new(value, min, max, step, jump)
    }

    fn validate(&self, text: &str, store: &Store) -> Option<String> {
        self.validation
            .as_ref()
            .and_then(|validation| validation.validate(text, store.localizer()))
    }

    pub fn dependencies(&self) -> Vec<Path> {
        let scope = self.scope.as_ref();
        let mut paths = self.visible.dependencies_scoped(scope);
        paths.extend(self.disabled.dependencies_scoped(scope));
        paths.extend(self.read_only.dependencies_scoped(scope));
        for binding in [&self.checked, &self.selected, &self.expanded]
            .into_iter()
            .flatten()
        {
            paths.extend(binding.dependencies_scoped(scope));
        }
        for binding in self.range.bindings() {
            paths.extend(binding.dependencies_scoped(scope));
        }
        if let Some(select) = &self.select {
            paths.extend(select.dependencies_scoped(scope));
        }
        if let Some(sort) = &self.sort {
            paths.extend(sort.dependencies_scoped(scope));
        }
        for span in &self.text {
            paths.extend(span.text.dependencies_scoped(scope));
            for binding in &span.bindings {
                paths.extend(binding.dependencies(scope));
            }
        }
        for template in [
            &self.label,
            &self.description,
            &self.href,
            &self.placeholder,
            &self.tooltip,
        ]
        .into_iter()
        .flatten()
        {
            paths.extend(template.dependencies_scoped(scope));
        }
        for binding in &self.style_bindings {
            paths.extend(binding.dependencies(scope));
        }
        for binding in &self.variable_bindings {
            paths.extend(binding.binding.dependencies_scoped(scope));
        }
        paths.extend(crate::style::variable_theme_dependencies(
            &self.style.variables,
        ));
        for layer in [
            &self.states.hover,
            &self.states.active,
            &self.states.focus,
            &self.states.disabled,
            &self.states.invalid,
            &self.states.dragover,
        ]
        .into_iter()
        .flatten()
        {
            paths.extend(layer.dependencies(scope));
        }
        for layer in self.variants.values() {
            paths.extend(layer.dependencies(scope));
        }
        paths
    }

    pub(crate) fn set_style(&mut self, style: Style) {
        self.style = style;
        self.text_mask = TextStyleMask::explicit();
        self.visibility_explicit = true;
        self.pointer_events_explicit = true;
        self.style_bindings.clear();
        self.variable_bindings.clear();
    }

    pub(crate) fn style_mut(&mut self) -> &mut Style {
        &mut self.style
    }

    pub(crate) fn set_states(&mut self, states: StateStyles) {
        self.states = states;
    }

    pub(crate) fn set_text(&mut self, text: Template) {
        assert!(
            self.kind == NodeKind::Text,
            "only text nodes carry text spans"
        );
        self.text = vec![TextSpan::new(text)];
    }

    pub(crate) fn set_label(&mut self, label: Option<Template>) {
        self.label = label;
    }

    pub(crate) fn set_visible(&mut self, visible: Binding) {
        self.visible = visible;
    }

    pub(crate) fn set_disabled(&mut self, disabled: Binding) {
        self.disabled = disabled;
    }

    pub(crate) fn set_role(&mut self, role: Role) {
        self.role = Some(role);
    }

    pub(crate) fn set_focusable(&mut self, focusable: bool) {
        self.focusable = focusable;
    }

    pub(crate) fn set_expanded(&mut self, expanded: Option<Binding>) {
        self.expanded = expanded;
    }

    pub(crate) fn set_scope(&mut self, scope: Option<Scope>) {
        self.scope = scope;
    }

    fn rich_resolved_spans(rich: &spes_data::RichText, base: &TextStylePatch) -> Vec<ResolvedSpan> {
        let text = rich.text();
        let total_chars = text.chars().count();
        let mut resolved = Vec::new();
        let mut cursor = 0;
        for span in rich.spans() {
            assert!(
                span.start >= cursor,
                "rich text spans are normalized and non-overlapping"
            );
            if span.start > cursor {
                let start = byte_offset(text, cursor);
                let end = byte_offset(text, span.start);
                resolved.push(ResolvedSpan {
                    text: text[start..end].to_string(),
                    style: base.clone(),
                });
            }
            let start = byte_offset(text, span.start);
            let end = byte_offset(text, span.end);
            let mut style = base.clone();
            style.merge(crate::parse::text_style_patch_from_properties(&span.style));
            resolved.push(ResolvedSpan {
                text: text[start..end].to_string(),
                style,
            });
            cursor = span.end;
        }
        if cursor < total_chars || resolved.is_empty() {
            let start = byte_offset(text, cursor.min(total_chars));
            resolved.push(ResolvedSpan {
                text: text[start..].to_string(),
                style: base.clone(),
            });
        }
        resolved
    }

    pub(crate) fn anonymous(mut self, base: Option<&Scope>) -> Self {
        self.name = None;
        self.parent = None;
        self.children.clear();
        self.scope = match (self.scope.take(), base) {
            (Some(scope), Some(base)) => Some(scope.with_base(base)),
            (Some(scope), None) => Some(scope),
            (None, Some(base)) => Some(base.clone()),
            (None, None) => None,
        };
        self
    }
}

fn byte_offset(text: &str, char_index: usize) -> usize {
    if char_index == 0 {
        return 0;
    }
    text.char_indices()
        .nth(char_index)
        .map_or(text.len(), |(offset, _)| offset)
}
