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
        let next = merge_value(slot, value);
        if *slot == next {
            return false;
        }
        *slot = next;
        self.revision += 1;
        self.dirty.push(path.clone());
        true
    }

    pub fn set_exact(&mut self, path: &Path, value: Value) -> bool {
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
        if matches!(before, Value::RichText(_)) && matches!(slot, Value::Text(_)) {
            *slot = merge_value(&before, slot.clone());
        }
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

fn merge_value(existing: &Value, incoming: Value) -> Value {
    match (existing, incoming) {
        (Value::RichText(old), Value::Text(text)) => Value::RichText(old.with_text(&text)),
        (Value::RichText(old), Value::RichText(new)) => Value::RichText(old.merged_with(&new)),
        (_, incoming) => incoming,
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
    fn rich_text_data_round_trips_and_merges_store_updates() {
        let value = Value::parse_toml(
            r##"
            [note]
            text = "Hello world"
            spans = [
                { start = 0, end = 5, color = "#ff0000" },
            ]
            "##,
        );
        let note = value
            .as_table()
            .get("note")
            .expect("note exists")
            .as_rich_text();
        assert_eq!(note.text(), "Hello world");
        assert_eq!(note.spans().len(), 1);
        let mut store = Store::new(value);
        let path = Path::parse("note");
        assert!(store.set(&path, Value::Text("Hello brave world".into())));
        let merged = store.expect(&path).as_rich_text();
        assert_eq!(merged.text(), "Hello brave world");
        assert_eq!(merged.spans().len(), 1);
        assert_eq!((merged.spans()[0].start, merged.spans()[0].end), (0, 5));
        assert!(store.modify(&path, |value| {
            *value = Value::Text("Hello brave wide world".into());
        }));
        let merged = store.expect(&path).as_rich_text();
        assert_eq!(merged.text(), "Hello brave wide world");
        assert_eq!((merged.spans()[0].start, merged.spans()[0].end), (0, 5));
        let update = Value::RichText(crate::RichText::new(
            "Hello brave wide world",
            vec![crate::RichTextSpan::new(
                6,
                11,
                [("font_weight".to_string(), Value::Int(700))]
                    .into_iter()
                    .collect(),
            )],
        ));
        assert!(store.set(&path, update));
        let merged = store.expect(&path).as_rich_text();
        assert_eq!(merged.spans().len(), 2);
        assert_eq!((merged.spans()[1].start, merged.spans()[1].end), (6, 11));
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
