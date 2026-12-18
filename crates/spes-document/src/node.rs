use crate::style::{Role, StateFlags, StateStyles, Style, Transition};
use spes_data::{Path, Store, Template, Value};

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

    pub fn resolve<'a>(&'a self, store: &'a Store) -> &'a Value {
        match self {
            Self::Literal(value) => value,
            Self::Path(path) => store.expect(path),
        }
    }

    pub fn dependencies(&self) -> Vec<Path> {
        match self {
            Self::Literal(_) => Vec::new(),
            Self::Path(path) => vec![path.clone()],
        }
    }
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

    pub(crate) fn attach(&mut self, parent: NodeId) {
        self.parent = Some(parent);
    }

    pub(crate) fn push_child(&mut self, child: NodeId) {
        self.children.push(child);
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

    pub fn resolve_style(&self, flags: StateFlags) -> Style {
        self.states.apply(&self.style, flags)
    }

    pub fn resolve(&self, store: &Store) -> ResolvedNode {
        let visible = self.visible.resolve(store).as_bool();
        let disabled = self.disabled.resolve(store).as_bool();
        let text = self.text.as_ref().map(|template| template.resolve(store));
        let label = self.label.as_ref().map(|template| template.resolve(store));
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
        let mut paths = self.visible.dependencies();
        paths.extend(self.disabled.dependencies());
        if let Some(template) = &self.text {
            paths.extend(template.dependencies());
        }
        if let Some(template) = &self.label {
            paths.extend(template.dependencies());
        }
        paths
    }

    pub(crate) fn set_style(&mut self, style: Style) {
        self.style = style;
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
}
