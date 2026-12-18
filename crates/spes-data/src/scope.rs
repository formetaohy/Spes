use crate::path::{Path, Segment};
use crate::store::Store;
use crate::template::Template;
use crate::value::Value;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum ScopeBinding {
    Literal(Value),
    Path(Path),
    Template(Template),
}

#[derive(Clone, Debug, PartialEq)]
enum Frame {
    List {
        source: Path,
        index: usize,
    },
    Props {
        bindings: BTreeMap<String, ScopeBinding>,
    },
}

enum Lookup<'a> {
    ListIndex { index: usize },
    ListItem { source: &'a Path, index: usize },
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
            frame: Frame::List { source, index },
        }
    }

    pub fn new(source: Path, index: usize) -> Self {
        Self::list(source, index)
    }

    pub fn props(parent: Option<Scope>, bindings: BTreeMap<String, ScopeBinding>) -> Self {
        Self {
            parent: parent.map(Arc::new),
            frame: Frame::Props { bindings },
        }
    }

    pub fn parent(&self) -> Option<&Scope> {
        self.parent.as_deref()
    }

    pub fn source(&self) -> &Path {
        match &self.frame {
            Frame::List { source, .. } => source,
            Frame::Props { .. } => self
                .parent()
                .expect("a props scope without a list ancestor")
                .source(),
        }
    }

    pub fn index(&self) -> usize {
        match &self.frame {
            Frame::List { index, .. } => *index,
            Frame::Props { .. } => self
                .parent()
                .expect("a props scope without a list ancestor")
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

    fn lookup(&self, head: &str) -> Option<Lookup<'_>> {
        match &self.frame {
            Frame::List { source, index } => match head {
                "index" => Some(Lookup::ListIndex { index: *index }),
                "item" => Some(Lookup::ListItem {
                    source,
                    index: *index,
                }),
                _ => None,
            },
            Frame::Props { bindings } => bindings.get(head).map(Lookup::Prop),
        }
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
        Frame::List { source, index } if !changed && *index == from => {
            changed = true;
            Frame::List {
                source: source.clone(),
                index: to,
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
            Lookup::ListIndex { .. } => None,
            Lookup::ListItem { source, index } => Some(append_item(source, index, rest)),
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
            Lookup::ListIndex { .. } => Vec::new(),
            Lookup::ListItem { source, index } => vec![append_item(source, index, rest)],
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
            let concrete = append_item(source, index, rest);
            store.expect(&concrete).clone()
        }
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
