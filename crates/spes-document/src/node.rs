use crate::style::Style;
use spes_data::{Path, Store, Template, Value};

slotmap::new_key_type! {
    pub struct NodeId;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Container,
    Text,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedNode {
    pub text: Option<String>,
    pub visible: bool,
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
    visible: Binding,
    style: Style,
}

impl Node {
    pub fn new_container(name: Option<String>) -> Self {
        Self {
            name,
            parent: None,
            children: Vec::new(),
            kind: NodeKind::Container,
            text: None,
            visible: Binding::Literal(Value::Bool(true)),
            style: Style::default(),
        }
    }

    pub fn new_text(name: Option<String>, text: Template) -> Self {
        Self {
            name,
            parent: None,
            children: Vec::new(),
            kind: NodeKind::Text,
            text: Some(text),
            visible: Binding::Literal(Value::Bool(true)),
            style: Style::default(),
        }
    }

    pub fn with_style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }

    pub fn with_visible(mut self, visible: Binding) -> Self {
        self.visible = visible;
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

    pub fn visible(&self) -> &Binding {
        &self.visible
    }

    pub fn style(&self) -> &Style {
        &self.style
    }

    pub(crate) fn set_style(&mut self, style: Style) {
        self.style = style;
    }

    pub(crate) fn set_text(&mut self, text: Template) {
        assert!(
            self.kind == NodeKind::Text,
            "only text nodes carry a text template"
        );
        self.text = Some(text);
    }

    pub(crate) fn set_visible(&mut self, visible: Binding) {
        self.visible = visible;
    }
}
