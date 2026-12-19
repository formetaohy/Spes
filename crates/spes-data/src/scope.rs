use crate::path::{Path, Segment};
use crate::store::Store;
use crate::template::Template;
use crate::value::Value;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct TreeItemScope {
    pub token: u64,
    pub list: Path,
    pub index: usize,
    pub depth: usize,
    pub size: usize,
    pub has_children: bool,
    pub expanded: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ScopeBinding {
    Literal(Value),
    Path(Path),
    Template(Template),
}

#[derive(Clone, Debug, PartialEq)]
enum Frame {
    List {
        token: u64,
        source: Path,
        index: usize,
    },
    TreeItem {
        token: u64,
        list: Path,
        index: usize,
        depth: usize,
        size: usize,
        has_children: bool,
        expanded: bool,
    },
    Props {
        token: Option<u64>,
        bindings: BTreeMap<String, ScopeBinding>,
    },
}

enum Lookup<'a> {
    ListIndex { index: usize },
    ListItem { source: &'a Path, index: usize },
    ConcreteItem { list: &'a Path, index: usize },
    Value(Value),
    Prop(&'a ScopeBinding),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Scope {
    parent: Option<Arc<Scope>>,
    frame: Frame,
}

impl Scope {
    pub fn list(source: Path, index: usize) -> Self {
        Self {
            parent: None,
            frame: Frame::List {
                token: 0,
                source,
                index,
            },
        }
    }

    pub fn list_item(parent: Option<Scope>, token: u64, source: Path, index: usize) -> Self {
        Self {
            parent: parent.map(Arc::new),
            frame: Frame::List {
                token,
                source,
                index,
            },
        }
    }

    pub fn new(source: Path, index: usize) -> Self {
        Self::list(source, index)
    }

    pub fn tree_item(parent: Option<Scope>, item: TreeItemScope) -> Self {
        Self {
            parent: parent.map(Arc::new),
            frame: Frame::TreeItem {
                token: item.token,
                list: item.list,
                index: item.index,
                depth: item.depth,
                size: item.size,
                has_children: item.has_children,
                expanded: item.expanded,
            },
        }
    }

    pub fn props(parent: Option<Scope>, bindings: BTreeMap<String, ScopeBinding>) -> Self {
        Self {
            parent: parent.map(Arc::new),
            frame: Frame::Props {
                token: None,
                bindings,
            },
        }
    }

    pub fn table_props(
        parent: Option<Scope>,
        token: u64,
        bindings: BTreeMap<String, ScopeBinding>,
    ) -> Self {
        Self {
            parent: parent.map(Arc::new),
            frame: Frame::Props {
                token: Some(token),
                bindings,
            },
        }
    }

    pub fn rebind_table_props(
        &self,
        token: u64,
        parent: Option<&Scope>,
        bindings: &BTreeMap<String, ScopeBinding>,
    ) -> Self {
        let (scope, changed) = replace_table_props(self, token, parent, bindings);
        assert!(changed, "the scope chain carries the table frame {token}");
        scope
    }

    pub fn parent(&self) -> Option<&Scope> {
        self.parent.as_deref()
    }

    pub fn source(&self) -> &Path {
        match &self.frame {
            Frame::List { source, .. } => source,
            Frame::TreeItem { list, .. } => list,
            Frame::Props { .. } => self
                .parent()
                .expect("a props scope without a list ancestor")
                .source(),
        }
    }

    pub fn index(&self) -> usize {
        match &self.frame {
            Frame::List { index, .. } | Frame::TreeItem { index, .. } => *index,
            Frame::Props { .. } => self
                .parent()
                .expect("a props scope without a tree ancestor")
                .index(),
        }
    }

    pub fn with_base(&self, base: &Scope) -> Self {
        attach_base(self, base)
    }

    pub fn rebind_index(&self, from: usize, to: usize) -> Self {
        let (scope, changed) = replace_index(self, from, to);
        assert!(
            changed,
            "the list item scope carries the previous index {from}"
        );
        scope
    }

    pub fn rebind_list(&self, token: u64, to: usize) -> Self {
        let (scope, changed) = replace_token(self, token, to);
        assert!(changed, "the scope carries the list token {token}");
        scope
    }

    pub fn rebind_tree(&self, item: &TreeItemScope) -> Self {
        let (scope, changed) = replace_tree(self, item);
        assert!(
            changed,
            "the scope chain carries the tree item {}",
            item.token
        );
        scope
    }

    fn lookup(&self, head: &str) -> Option<Lookup<'_>> {
        match &self.frame {
            Frame::List { source, index, .. } => match head {
                "index" => Some(Lookup::ListIndex { index: *index }),
                "item" => Some(Lookup::ListItem {
                    source,
                    index: *index,
                }),
                _ => None,
            },
            Frame::TreeItem {
                list,
                index,
                depth,
                size,
                has_children,
                expanded,
                ..
            } => match head {
                "index" => Some(Lookup::ListIndex { index: *index }),
                "item" => Some(Lookup::ConcreteItem {
                    list,
                    index: *index,
                }),
                "depth" => Some(Lookup::Value(Value::Int(*depth as i64))),
                "size" => Some(Lookup::Value(Value::Int(*size as i64))),
                "has_children" => Some(Lookup::Value(Value::Bool(*has_children))),
                "expanded" => Some(Lookup::Value(Value::Bool(*expanded))),
                _ => None,
            },
            Frame::Props { bindings, .. } => bindings.get(head).map(Lookup::Prop),
        }
    }
}

fn replace_tree(scope: &Scope, item: &TreeItemScope) -> (Scope, bool) {
    let mut changed = false;
    let mut next_parent = None;
    if let Some(current) = &scope.parent {
        let (replaced, nested_changed) = replace_tree(current, item);
        changed = nested_changed;
        next_parent = Some(Arc::new(replaced));
    }
    match &scope.frame {
        Frame::TreeItem {
            token: frame_token, ..
        } if *frame_token == item.token => (
            Scope {
                parent: next_parent,
                frame: Frame::TreeItem {
                    token: item.token,
                    list: item.list.clone(),
                    index: item.index,
                    depth: item.depth,
                    size: item.size,
                    has_children: item.has_children,
                    expanded: item.expanded,
                },
            },
            true,
        ),
        _ => (
            Scope {
                parent: next_parent,
                frame: scope.frame.clone(),
            },
            changed,
        ),
    }
}

fn replace_table_props(
    scope: &Scope,
    token: u64,
    parent: Option<&Scope>,
    bindings: &BTreeMap<String, ScopeBinding>,
) -> (Scope, bool) {
    let mut changed = false;
    let mut next_parent = None;
    if let Some(current) = &scope.parent {
        let (replaced, nested_changed) = replace_table_props(current, token, parent, bindings);
        changed = nested_changed;
        next_parent = Some(Arc::new(replaced));
    }
    match &scope.frame {
        Frame::Props {
            token: Some(frame_token),
            ..
        } if *frame_token == token => (
            Scope {
                parent: parent.cloned().map(Arc::new),
                frame: Frame::Props {
                    token: Some(token),
                    bindings: bindings.clone(),
                },
            },
            true,
        ),
        _ => (
            Scope {
                parent: next_parent,
                frame: scope.frame.clone(),
            },
            changed,
        ),
    }
}

fn attach_base(scope: &Scope, base: &Scope) -> Scope {
    let parent = match &scope.parent {
        Some(parent) => Some(Arc::new(attach_base(parent, base))),
        None => Some(Arc::new(base.clone())),
    };
    Scope {
        parent,
        frame: scope.frame.clone(),
    }
}

fn replace_index(scope: &Scope, from: usize, to: usize) -> (Scope, bool) {
    let mut changed = false;
    let mut parent = None;
    if let Some(current) = &scope.parent {
        let (replaced, nested_changed) = replace_index(current, from, to);
        changed = nested_changed;
        parent = Some(Arc::new(replaced));
    }
    let frame = match &scope.frame {
        Frame::List {
            token,
            source,
            index,
        } if !changed && *index == from => {
            changed = true;
            Frame::List {
                token: *token,
                source: source.clone(),
                index: to,
            }
        }
        Frame::TreeItem {
            token,
            list,
            index,
            depth,
            size,
            has_children,
            expanded,
        } if !changed && *index == from => {
            changed = true;
            Frame::TreeItem {
                token: *token,
                list: list.clone(),
                index: to,
                depth: *depth,
                size: *size,
                has_children: *has_children,
                expanded: *expanded,
            }
        }
        other => other.clone(),
    };
    (Scope { parent, frame }, changed)
}

fn replace_token(scope: &Scope, token: u64, to: usize) -> (Scope, bool) {
    let mut changed = false;
    let mut parent = None;
    if let Some(current) = &scope.parent {
        let (replaced, nested_changed) = replace_token(current, token, to);
        changed = nested_changed;
        parent = Some(Arc::new(replaced));
    }
    let frame = match &scope.frame {
        Frame::List {
            token: frame_token,
            source,
            index,
        } if *frame_token == token => {
            changed = true;
            Frame::List {
                token: *frame_token,
                source: source.clone(),
                index: to,
            }
        }
        Frame::TreeItem {
            token: frame_token,
            list,
            depth,
            size,
            has_children,
            expanded,
            ..
        } if *frame_token == token => {
            changed = true;
            Frame::TreeItem {
                token: *frame_token,
                list: list.clone(),
                index: to,
                depth: *depth,
                size: *size,
                has_children: *has_children,
                expanded: *expanded,
            }
        }
        other => other.clone(),
    };
    (Scope { parent, frame }, changed)
}

fn split(path: &Path) -> Option<(&str, &[Segment])> {
    match path.segments().first() {
        Some(Segment::Key(key)) => Some((key.as_str(), &path.segments()[1..])),
        _ => None,
    }
}

fn concat(prefix: Path, rest: &[Segment]) -> Path {
    let mut segments = prefix.segments().to_vec();
    segments.extend_from_slice(rest);
    Path::from_segments(segments)
}

fn append_item(source: &Path, index: usize, rest: &[Segment]) -> Path {
    let mut segments = source.segments().to_vec();
    segments.push(Segment::Index(index));
    segments.extend_from_slice(rest);
    Path::from_segments(segments)
}

pub fn concrete_path(path: &Path, scope: Option<&Scope>) -> Option<Path> {
    let Some(scope) = scope else {
        return Some(path.clone());
    };
    if let Some((head, rest)) = split(path)
        && let Some(lookup) = scope.lookup(head)
    {
        return match lookup {
            Lookup::ListIndex { .. } | Lookup::Value(_) => None,
            Lookup::ListItem { source, index } => {
                let base = concrete_path(source, scope.parent()).unwrap_or_else(|| {
                    panic!("the list source path {source} resolves to a data path")
                });
                Some(append_item(&base, index, rest))
            }
            Lookup::ConcreteItem { list, index } => Some(append_item(list, index, rest)),
            Lookup::Prop(binding) => match binding {
                ScopeBinding::Literal(_) | ScopeBinding::Template(_) => None,
                ScopeBinding::Path(outer) => {
                    let combined = concat(outer.clone(), rest);
                    concrete_path(&combined, scope.parent())
                }
            },
        };
    }
    concrete_path(path, scope.parent())
}

pub fn path_dependencies(path: &Path, scope: Option<&Scope>) -> Vec<Path> {
    let Some(scope) = scope else {
        return vec![path.clone()];
    };
    if let Some((head, rest)) = split(path)
        && let Some(lookup) = scope.lookup(head)
    {
        return match lookup {
            Lookup::ListIndex { .. } | Lookup::Value(_) => Vec::new(),
            Lookup::ListItem { source, index } => {
                let base = concrete_path(source, scope.parent()).unwrap_or_else(|| {
                    panic!("the list source path {source} resolves to a data path")
                });
                vec![append_item(&base, index, rest)]
            }
            Lookup::ConcreteItem { list, index } => vec![append_item(list, index, rest)],
            Lookup::Prop(binding) => match binding {
                ScopeBinding::Literal(_) => Vec::new(),
                ScopeBinding::Template(template) => template.dependencies_scoped(scope.parent()),
                ScopeBinding::Path(outer) => {
                    let combined = concat(outer.clone(), rest);
                    path_dependencies(&combined, scope.parent())
                }
            },
        };
    }
    path_dependencies(path, scope.parent())
}

pub fn resolve_path(path: &Path, scope: Option<&Scope>) -> Path {
    concrete_path(path, scope)
        .unwrap_or_else(|| panic!("the binding {path} is read-only or refers to a literal value"))
}

pub fn resolve_value<'a>(store: &'a Store, path: &Path, scope: Option<&Scope>) -> Cow<'a, Value> {
    match concrete_path(path, scope) {
        Some(concrete) => Cow::Borrowed(store.expect(&concrete)),
        None => Cow::Owned(resolve_owned(store, path, scope)),
    }
}

fn resolve_owned(store: &Store, path: &Path, scope: Option<&Scope>) -> Value {
    let scope = scope.expect("a literal or index binding requires a scope");
    let (head, rest) =
        split(path).unwrap_or_else(|| panic!("the path {path} cannot be resolved without a scope"));
    let Some(lookup) = scope.lookup(head) else {
        return resolve_owned(store, path, scope.parent());
    };
    match lookup {
        Lookup::ListIndex { index } => {
            assert!(
                rest.is_empty(),
                "the index binding has no child path: {path}"
            );
            Value::Int(index as i64)
        }
        Lookup::ListItem { source, index } => {
            let base = concrete_path(source, scope.parent())
                .unwrap_or_else(|| panic!("the list source path {source} resolves to a data path"));
            let concrete = append_item(&base, index, rest);
            store.expect(&concrete).clone()
        }
        Lookup::ConcreteItem { list, index } => {
            let concrete = append_item(list, index, rest);
            store.expect(&concrete).clone()
        }
        Lookup::Value(value) => navigate(value, rest, path),
        Lookup::Prop(ScopeBinding::Literal(value)) => navigate(value.clone(), rest, path),
        Lookup::Prop(ScopeBinding::Template(template)) => {
            let text = template.resolve_scoped(store, scope.parent());
            navigate(Value::Text(text), rest, path)
        }
        Lookup::Prop(ScopeBinding::Path(outer)) => {
            let combined = concat(outer.clone(), rest);
            resolve_value(store, &combined, scope.parent()).into_owned()
        }
    }
}

fn navigate(mut value: Value, rest: &[Segment], path: &Path) -> Value {
    for segment in rest {
        value = value
            .get(segment)
            .unwrap_or_else(|| panic!("the data path {path} does not exist"))
            .clone();
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn props_bind_paths_literals_and_templates() {
        let store = Store::new(Value::parse_toml(
            r#"
            user = { name = "ada" }
            count = 3
            items = [{ id = 7 }, { id = 8 }]
            "#,
        ));
        let parent = Scope::list(Path::parse("items"), 1);
        let mut bindings = BTreeMap::new();
        bindings.insert(
            "name".to_string(),
            ScopeBinding::Path(Path::parse("user.name")),
        );
        bindings.insert("count".to_string(), ScopeBinding::Literal(Value::Int(5)));
        bindings.insert(
            "label".to_string(),
            ScopeBinding::Template(Template::parse("{user.name} #{item.id}")),
        );
        bindings.insert(
            "items".to_string(),
            ScopeBinding::Path(Path::parse("items")),
        );
        let scope = Scope::props(Some(parent), bindings);
        assert_eq!(
            resolve_value(&store, &Path::parse("name"), Some(&scope)).as_text(),
            "ada"
        );
        assert_eq!(
            resolve_value(&store, &Path::parse("count"), Some(&scope)).as_int(),
            5
        );
        assert_eq!(
            resolve_value(&store, &Path::parse("label"), Some(&scope)).as_text(),
            "ada #8"
        );
        assert_eq!(
            resolve_value(&store, &Path::parse("item.id"), Some(&scope)).as_int(),
            8
        );
        assert_eq!(
            resolve_path(&Path::parse("name"), Some(&scope)),
            Path::parse("user.name")
        );
        assert_eq!(
            path_dependencies(&Path::parse("name"), Some(&scope)),
            vec![Path::parse("user.name")]
        );
        assert_eq!(
            path_dependencies(&Path::parse("count"), Some(&scope)),
            Vec::<Path>::new()
        );
        assert_eq!(
            path_dependencies(&Path::parse("label"), Some(&scope))
                .into_iter()
                .map(|path| path.to_string())
                .collect::<Vec<_>>(),
            vec!["user.name".to_string(), "items.1.id".to_string()]
        );
        let rebound = scope.rebind_index(1, 0);
        assert_eq!(
            resolve_value(&store, &Path::parse("label"), Some(&rebound)).as_text(),
            "ada #7"
        );
    }

    #[test]
    fn nested_list_scopes_resolve_and_rebind_outer_items() {
        let store = Store::new(Value::parse_toml(
            r#"
            groups = [
                { children = [{ label = "g0c0" }, { label = "g0c1" }] },
                { children = [{ label = "g1c0" }, { label = "g1c1" }] },
            ]
            "#,
        ));
        let outer = Scope::list_item(None, 10, Path::parse("groups"), 0);
        let inner = Scope::list_item(Some(outer.clone()), 20, Path::parse("item.children"), 1);
        assert_eq!(
            resolve_value(&store, &Path::parse("item.label"), Some(&inner)).as_text(),
            "g0c1"
        );
        assert_eq!(
            concrete_path(&Path::parse("item.label"), Some(&inner)),
            Some(Path::parse("groups.0.children.1.label"))
        );
        assert_eq!(
            path_dependencies(&Path::parse("item.label"), Some(&inner)),
            vec![Path::parse("groups.0.children.1.label")]
        );
        let moved = inner.rebind_list(10, 1);
        assert_eq!(
            resolve_value(&store, &Path::parse("item.label"), Some(&moved)).as_text(),
            "g1c1"
        );
        assert_eq!(moved.index(), 1);
        let inner_moved = moved.rebind_list(20, 0);
        assert_eq!(
            resolve_value(&store, &Path::parse("item.label"), Some(&inner_moved)).as_text(),
            "g1c0"
        );
        assert_eq!(outer.index(), 0);
    }

    #[test]
    fn tree_item_scope_resolves_nested_items_and_rebinds() {
        let store = Store::new(Value::parse_toml(
            r#"
            nodes = [
                { id = 1, open = true, children = [
                    { id = 11, label = "child-a" },
                    { id = 12, label = "child-b" },
                ] },
            ]
            "#,
        ));
        let item = TreeItemScope {
            token: 7,
            list: Path::parse("nodes.0.children"),
            index: 1,
            depth: 1,
            size: 2,
            has_children: false,
            expanded: false,
        };
        let scope = Scope::tree_item(None, item.clone());
        assert_eq!(
            resolve_value(&store, &Path::parse("item.label"), Some(&scope)).as_text(),
            "child-b"
        );
        assert_eq!(
            concrete_path(&Path::parse("item.id"), Some(&scope)),
            Some(Path::parse("nodes.0.children.1.id"))
        );
        assert_eq!(
            resolve_value(&store, &Path::parse("depth"), Some(&scope)).as_int(),
            1
        );
        assert_eq!(
            resolve_value(&store, &Path::parse("size"), Some(&scope)).as_int(),
            2
        );
        assert!(!resolve_value(&store, &Path::parse("has_children"), Some(&scope)).as_bool());
        assert_eq!(scope.index(), 1);
        let moved = scope.rebind_tree(&TreeItemScope { index: 0, ..item });
        assert_eq!(
            resolve_value(&store, &Path::parse("item.label"), Some(&moved)).as_text(),
            "child-a"
        );
        assert_eq!(moved.index(), 0);
    }

    #[test]
    fn scopes_attach_base_below_component_frames() {
        let store = Store::new(Value::parse_toml(
            r#"
            user = { name = "ada" }
            items = [{ id = 7 }, { id = 8 }]
            "#,
        ));
        let mut bindings = BTreeMap::new();
        bindings.insert(
            "who".to_string(),
            ScopeBinding::Path(Path::parse("user.name")),
        );
        bindings.insert("id".to_string(), ScopeBinding::Path(Path::parse("item.id")));
        let component = Scope::props(None, bindings);
        let base = Scope::list(Path::parse("items"), 1);
        let scope = component.with_base(&base);
        assert_eq!(
            resolve_value(&store, &Path::parse("who"), Some(&scope)).as_text(),
            "ada"
        );
        assert_eq!(
            resolve_value(&store, &Path::parse("id"), Some(&scope)).as_int(),
            8
        );
        let rebound = scope.rebind_index(1, 0);
        assert_eq!(
            resolve_value(&store, &Path::parse("id"), Some(&rebound)).as_int(),
            7
        );
    }
}
