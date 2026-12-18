use crate::path::{Path, Segment};
use crate::store::Store;
use crate::value::Value;
use std::borrow::Cow;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    source: Path,
    index: usize,
}

impl Scope {
    pub fn new(source: Path, index: usize) -> Self {
        Self { source, index }
    }

    pub fn source(&self) -> &Path {
        &self.source
    }

    pub fn index(&self) -> usize {
        self.index
    }
}

pub fn concrete_path(path: &Path, scope: Option<&Scope>) -> Option<Path> {
    let Some(scope) = scope else {
        return Some(path.clone());
    };
    let segments = path.segments();
    if let Some(Segment::Key(key)) = segments.first() {
        if key == "index" {
            assert!(
                segments.len() == 1,
                "the index binding has no child path: {path}"
            );
            return None;
        }
        if key == "item" {
            let mut concrete = scope.source.segments().to_vec();
            concrete.push(Segment::Index(scope.index));
            concrete.extend_from_slice(&segments[1..]);
            return Some(Path::from_segments(concrete));
        }
    }
    Some(path.clone())
}

pub fn resolve_path(path: &Path, scope: Option<&Scope>) -> Path {
    concrete_path(path, scope).unwrap_or_else(|| panic!("the binding {path} is a read-only index"))
}

pub fn resolve_value<'a>(store: &'a Store, path: &Path, scope: Option<&Scope>) -> Cow<'a, Value> {
    match concrete_path(path, scope) {
        Some(concrete) => Cow::Borrowed(store.expect(&concrete)),
        None => {
            let scope = scope.expect("an index binding requires a scope");
            Cow::Owned(Value::Int(scope.index as i64))
        }
    }
}
