use crate::style::{Role, StateFlags, StateStyles, Style, Transition};
use spes_data::{Path, Scope, Store, Template, Value, concrete_path, resolve_value};
use spes_input::KeyChord;
use std::borrow::Cow;
use std::collections::HashMap;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Container,
    Text,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedNode {
    pub text: Option<String>,
    pub label: Option<String>,
    pub visible: bool,
    pub disabled: bool,
    pub style: Style,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Binding {
    Literal(Value),
    Path(Path),
}

impl Binding {
    pub fn parse_toml(value: &toml::Value) -> Self {
        match value {
            toml::Value::String(text) => {
                if text.starts_with('{') && text.ends_with('}') && text.len() >= 2 {
                    Self::Path(Path::parse(&text[1..text.len() - 1]))
                } else {
                    panic!("a binding string must be a single braced path: {text:?}")
                }
            }
            toml::Value::Boolean(flag) => Self::Literal(Value::Bool(*flag)),
            other => panic!("a binding must be a bool or a braced path, found {other:?}"),
        }
    }

    pub fn resolve_scoped<'a>(&'a self, store: &'a Store, scope: Option<&Scope>) -> Cow<'a, Value> {
        match self {
            Self::Literal(value) => Cow::Borrowed(value),
            Self::Path(path) => resolve_value(store, path, scope),
        }
    }

    pub fn dependencies(&self) -> Vec<Path> {
        match self {
            Self::Literal(_) => Vec::new(),
            Self::Path(path) => vec![path.clone()],
        }
    }

    pub fn dependencies_scoped(&self, scope: Option<&Scope>) -> Vec<Path> {
        match self {
            Self::Literal(_) => Vec::new(),
            Self::Path(path) => concrete_path(path, scope).into_iter().collect(),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct NodeTemplate {
    pub(crate) node: Node,
    pub(crate) children: Vec<NodeTemplate>,
}

#[derive(Clone, Debug)]
struct ListSpec {
    source: Path,
    extent: f32,
    template: Box<NodeTemplate>,
}

#[derive(Clone, Debug)]
pub struct Node {
    name: Option<String>,
    parent: Option<NodeId>,
    children: Vec<NodeId>,
    kind: NodeKind,
    text: Option<Template>,
    label: Option<Template>,
    visible: Binding,
    disabled: Binding,
    focusable: bool,
    role: Option<Role>,
    style: Style,
    states: StateStyles,
    transition: Transition,
    scope: Option<Scope>,
    list: Option<ListSpec>,
    on_click: Option<String>,
    keymap: HashMap<KeyChord, String>,
}

impl Node {
    pub fn new_container(name: Option<String>) -> Self {
        Self {
            name,
            parent: None,
            children: Vec::new(),
            kind: NodeKind::Container,
            text: None,
            label: None,
            visible: Binding::Literal(Value::Bool(true)),
            disabled: Binding::Literal(Value::Bool(false)),
            focusable: false,
            role: None,
            style: Style::default(),
            states: StateStyles::default(),
            transition: Transition::Instant,
            scope: None,
            list: None,
            on_click: None,
            keymap: HashMap::new(),
        }
    }

    pub fn new_text(name: Option<String>, text: Template) -> Self {
        Self {
            name,
            parent: None,
            children: Vec::new(),
            kind: NodeKind::Text,
            text: Some(text),
            label: None,
            visible: Binding::Literal(Value::Bool(true)),
            disabled: Binding::Literal(Value::Bool(false)),
            focusable: false,
            role: None,
            style: Style::default(),
            states: StateStyles::default(),
            transition: Transition::Instant,
            scope: None,
            list: None,
            on_click: None,
            keymap: HashMap::new(),
        }
    }

    pub fn with_style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }

    pub fn with_states(mut self, states: StateStyles) -> Self {
        self.states = states;
        self
    }

    pub fn with_transition(mut self, transition: Transition) -> Self {
        self.transition = transition;
        self
    }

    pub fn with_visible(mut self, visible: Binding) -> Self {
        self.visible = visible;
        self
    }

    pub fn with_disabled(mut self, disabled: Binding) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn with_focusable(mut self, focusable: bool) -> Self {
        self.focusable = focusable;
        self
    }

    pub fn with_role(mut self, role: Option<Role>) -> Self {
        if role == Some(Role::TextInput) {
            assert!(
                self.kind == NodeKind::Text,
                "a text_input role requires a text node"
            );
            assert!(
                self.text
                    .as_ref()
                    .is_some_and(|template| template.single_binding().is_some()),
                "a text_input text must bind a single data path"
            );
        }
        self.role = role;
        self
    }

    pub fn with_label(mut self, label: Option<Template>) -> Self {
        self.label = label;
        self
    }

    pub(crate) fn with_list(mut self, source: Path, extent: f32, template: NodeTemplate) -> Self {
        assert!(
            self.kind == NodeKind::Container,
            "only a container node can declare for_each"
        );
        assert!(
            extent > 0.0 && extent.is_finite(),
            "a list item_extent is a positive finite number"
        );
        self.list = Some(ListSpec {
            source,
            extent,
            template: Box::new(template),
        });
        self
    }

    pub(crate) fn with_on_click(mut self, action: Option<String>) -> Self {
        self.on_click = action;
        self
    }

    pub(crate) fn with_keymap(mut self, keymap: HashMap<KeyChord, String>) -> Self {
        self.keymap = keymap;
        self
    }

    pub(crate) fn attach(&mut self, parent: NodeId) {
        self.parent = Some(parent);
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

    pub fn kind(&self) -> NodeKind {
        self.kind
    }

    pub fn text(&self) -> Option<&Template> {
        self.text.as_ref()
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

    pub fn focusable(&self) -> bool {
        self.focusable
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

    pub fn states(&self) -> &StateStyles {
        &self.states
    }

    pub fn transition(&self) -> Transition {
        self.transition
    }

    pub fn scope(&self) -> Option<&Scope> {
        self.scope.as_ref()
    }

    pub fn list_source(&self) -> Option<&Path> {
        self.list.as_ref().map(|list| &list.source)
    }

    pub fn list_extent(&self) -> Option<f32> {
        self.list.as_ref().map(|list| list.extent)
    }

    pub(crate) fn list_spec(&self) -> Option<(&Path, f32, &NodeTemplate)> {
        self.list
            .as_ref()
            .map(|list| (&list.source, list.extent, list.template.as_ref()))
    }

    pub fn on_click(&self) -> Option<&str> {
        self.on_click.as_deref()
    }

    pub fn keymap(&self) -> &HashMap<KeyChord, String> {
        &self.keymap
    }

    pub fn resolve_style(&self, flags: StateFlags) -> Style {
        self.states.apply(&self.style, flags)
    }

    pub fn resolve(&self, store: &Store) -> ResolvedNode {
        let scope = self.scope.as_ref();
        let visible = self.visible.resolve_scoped(store, scope).as_bool();
        let disabled = self.disabled.resolve_scoped(store, scope).as_bool();
        let text = self
            .text
            .as_ref()
            .map(|template| template.resolve_scoped(store, scope));
        let label = self
            .label
            .as_ref()
            .map(|template| template.resolve_scoped(store, scope));
        let style = self.resolve_style(StateFlags {
            disabled,
            ..StateFlags::default()
        });
        ResolvedNode {
            text,
            label,
            visible,
            disabled,
            style,
        }
    }

    pub fn dependencies(&self) -> Vec<Path> {
        let scope = self.scope.as_ref();
        let mut paths = self.visible.dependencies_scoped(scope);
        paths.extend(self.disabled.dependencies_scoped(scope));
        if let Some(template) = &self.text {
            paths.extend(template.dependencies_scoped(scope));
        }
        if let Some(template) = &self.label {
            paths.extend(template.dependencies_scoped(scope));
        }
        paths
    }

    pub(crate) fn set_style(&mut self, style: Style) {
        self.style = style;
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
            "only text nodes carry a text template"
        );
        self.text = Some(text);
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

    pub(crate) fn set_scope(&mut self, scope: Scope) {
        self.scope = Some(scope);
    }

    pub(crate) fn anonymous(mut self, scope: Scope) -> Self {
        self.name = None;
        self.parent = None;
        self.children.clear();
        self.scope = Some(scope);
        self
    }
}
