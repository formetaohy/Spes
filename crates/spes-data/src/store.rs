use crate::path::Path;
use crate::value::Value;

pub struct Store {
    root: Value,
    revision: u64,
    dirty: Vec<Path>,
}

impl Store {
    pub fn new(root: Value) -> Self {
        Self {
            root,
            revision: 0,
            dirty: Vec::new(),
        }
    }

    pub fn root(&self) -> &Value {
        &self.root
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn get(&self, path: &Path) -> Option<&Value> {
        path.segments()
            .iter()
            .try_fold(&self.root, |value, segment| value.get(segment))
    }

    pub fn expect(&self, path: &Path) -> &Value {
        self.get(path)
            .unwrap_or_else(|| panic!("the data path {path} does not exist"))
    }

    pub fn set(&mut self, path: &Path, value: Value) -> bool {
        let slot = slot_mut(&mut self.root, path);
        if *slot == value {
            return false;
        }
        *slot = value;
        self.revision += 1;
        self.dirty.push(path.clone());
        true
    }

    pub fn modify(&mut self, path: &Path, change: impl FnOnce(&mut Value)) -> bool {
        let slot = slot_mut(&mut self.root, path);
        let before = slot.clone();
        change(slot);
        if *slot == before {
            return false;
        }
        self.revision += 1;
        self.dirty.push(path.clone());
        true
    }

    pub fn take_dirty(&mut self) -> Vec<Path> {
        std::mem::take(&mut self.dirty)
    }
}

fn slot_mut<'a>(root: &'a mut Value, path: &Path) -> &'a mut Value {
    let mut current = root;
    for segment in path.segments() {
        current = current
            .get_mut(segment)
            .unwrap_or_else(|| panic!("the data path {path} does not exist"));
    }
    current
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::Value;

    fn store() -> Store {
        Store::new(Value::parse_toml(
            r#"
            count = 1
            user = { name = "ada", tags = ["a", "b"] }
            "#,
        ))
    }

    #[test]
    fn set_records_dirty_path_and_revision() {
        let mut store = store();
        let path = Path::parse("user.name");
        assert_eq!(store.expect(&path).as_text(), "ada");
        assert!(store.set(&path, Value::Text("grace".into())));
        assert_eq!(store.revision(), 1);
        assert_eq!(store.take_dirty(), vec![path.clone()]);
        assert!(!store.set(&path, Value::Text("grace".into())));
        assert_eq!(store.revision(), 1);
    }

    #[test]
    fn list_indexes_resolve() {
        let store = store();
        assert_eq!(store.expect(&Path::parse("user.tags.1")).as_text(), "b");
    }

    #[test]
    fn modify_updates_scalar() {
        let mut store = store();
        let path = Path::parse("count");
        assert!(store.modify(&path, |value| {
            *value = Value::Int(value.as_int() + 1);
        }));
        assert_eq!(store.expect(&path).as_int(), 2);
        assert_eq!(store.take_dirty(), vec![path]);
    }
}
