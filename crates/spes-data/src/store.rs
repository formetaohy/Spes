use crate::path::Path;
use crate::value::Value;
use spes_locale::Localizer;
use std::collections::HashMap;
use std::rc::Rc;

const HISTORY_LIMIT: usize = 256;

#[derive(Clone, Debug, PartialEq)]
struct HistoryChange {
    path: Path,
    before: Value,
    after: Value,
}

struct HistoryEntry {
    label: String,
    key: Option<String>,
    changes: Vec<HistoryChange>,
}

impl HistoryEntry {
    fn new(label: String, key: Option<String>) -> Self {
        Self {
            label,
            key,
            changes: Vec::new(),
        }
    }

    fn record(&mut self, path: &Path, before: Value, after: Value) {
        if let Some(last) = self.changes.last_mut()
            && last.path == *path
        {
            last.after = after;
            return;
        }
        self.changes.push(HistoryChange {
            path: path.clone(),
            before,
            after,
        });
    }

    fn merge(&mut self, next: HistoryEntry) {
        let mut order = Vec::new();
        let mut net: HashMap<Path, (Value, Value)> = HashMap::new();
        for change in self.changes.drain(..).chain(next.changes) {
            if let Some(entry) = net.get_mut(&change.path) {
                entry.1 = change.after;
                continue;
            }
            order.push(change.path.clone());
            net.insert(change.path, (change.before, change.after));
        }
        self.changes = order
            .into_iter()
            .filter_map(|path| {
                let (before, after) = net.remove(&path).expect("the merged path exists");
                (before != after).then_some(HistoryChange {
                    path,
                    before,
                    after,
                })
            })
            .collect();
    }
}

struct Transaction {
    entry: HistoryEntry,
    depth: usize,
}

pub struct Store {
    root: Value,
    revision: u64,
    dirty: Vec<Path>,
    undo_stack: Vec<HistoryEntry>,
    redo_stack: Vec<HistoryEntry>,
    transaction: Option<Transaction>,
    localizer: Rc<Localizer>,
}

impl Store {
    pub fn new(root: Value) -> Self {
        Self {
            root,
            revision: 0,
            dirty: Vec::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            transaction: None,
            localizer: Rc::new(Localizer::default()),
        }
    }

    pub fn localizer(&self) -> &Localizer {
        &self.localizer
    }

    pub fn set_localizer(&mut self, localizer: Rc<Localizer>) {
        self.localizer = localizer;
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

    pub fn begin_transaction(&mut self, label: impl Into<String>) {
        self.begin_with_key(label.into(), None);
    }

    pub fn begin_coalesced_transaction(
        &mut self,
        label: impl Into<String>,
        key: impl Into<String>,
    ) {
        let key = key.into();
        assert!(!key.is_empty(), "a history coalescing key is non-empty");
        self.begin_with_key(label.into(), Some(key));
    }

    fn begin_with_key(&mut self, label: String, key: Option<String>) {
        match &mut self.transaction {
            Some(transaction) => {
                transaction.depth += 1;
                if transaction.entry.key.is_none() {
                    transaction.entry.key = key;
                }
            }
            None => {
                self.transaction = Some(Transaction {
                    entry: HistoryEntry::new(label, key),
                    depth: 1,
                });
            }
        }
    }

    pub fn commit_transaction(&mut self) {
        let finished = {
            let transaction = self
                .transaction
                .as_mut()
                .expect("a transaction is active before it commits");
            assert!(transaction.depth > 0, "transaction depth stays positive");
            transaction.depth -= 1;
            transaction.depth == 0
        };
        if !finished {
            return;
        }
        let mut entry = self
            .transaction
            .take()
            .expect("the finished transaction exists")
            .entry;
        entry.changes.retain(|change| change.before != change.after);
        if entry.changes.is_empty() {
            return;
        }
        let coalesces = entry.key.as_ref().is_some_and(|key| {
            self.undo_stack.last().and_then(|last| last.key.as_ref()) == Some(key)
        });
        if coalesces {
            self.undo_stack
                .last_mut()
                .expect("the coalesced history entry exists")
                .merge(entry);
            if self
                .undo_stack
                .last()
                .is_some_and(|entry| entry.changes.is_empty())
            {
                self.undo_stack.pop();
            }
        } else {
            self.undo_stack.push(entry);
            if self.undo_stack.len() > HISTORY_LIMIT {
                self.undo_stack.remove(0);
            }
        }
        self.redo_stack.clear();
    }

    pub fn transaction_active(&self) -> bool {
        self.transaction.is_some()
    }

    pub fn can_undo(&self) -> bool {
        self.transaction.is_none() && !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        self.transaction.is_none() && !self.redo_stack.is_empty()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo_stack.last().map(|entry| entry.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo_stack.last().map(|entry| entry.label.as_str())
    }

    pub fn undo(&mut self) -> Option<String> {
        assert!(
            self.transaction.is_none(),
            "a history step rewinds only between transactions"
        );
        let entry = self.undo_stack.pop()?;
        let label = entry.label.clone();
        for change in entry.changes.iter().rev() {
            self.set_exact(&change.path, change.before.clone());
        }
        self.redo_stack.push(entry);
        if let Some(last) = self.undo_stack.last_mut() {
            last.key = None;
        }
        Some(label)
    }

    pub fn redo(&mut self) -> Option<String> {
        assert!(
            self.transaction.is_none(),
            "a history step replays only between transactions"
        );
        let entry = self.redo_stack.pop()?;
        let label = entry.label.clone();
        for change in &entry.changes {
            self.set_exact(&change.path, change.after.clone());
        }
        self.undo_stack.push(entry);
        if let Some(last) = self.undo_stack.last_mut() {
            last.key = None;
        }
        Some(label)
    }

    pub fn clear_history(&mut self) {
        assert!(
            self.transaction.is_none(),
            "history clears only between transactions"
        );
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    fn record(&mut self, path: &Path, before: Value, after: Value) {
        if let Some(transaction) = self.transaction.as_mut() {
            transaction.entry.record(path, before, after);
        }
    }

    pub fn set(&mut self, path: &Path, value: Value) -> bool {
        let recording = self.transaction_active();
        let (before, after) = {
            let slot = slot_mut(&mut self.root, path);
            let before = recording.then(|| slot.clone());
            let next = merge_value(slot, value);
            if *slot == next {
                return false;
            }
            *slot = next;
            (before, slot.clone())
        };
        self.revision += 1;
        self.dirty.push(path.clone());
        if let Some(before) = before {
            self.record(path, before, after);
        }
        true
    }

    pub fn set_exact(&mut self, path: &Path, value: Value) -> bool {
        let recording = self.transaction_active();
        let (before, after) = {
            let slot = slot_mut(&mut self.root, path);
            if *slot == value {
                return false;
            }
            if recording {
                let before = slot.clone();
                *slot = value;
                (Some(before), Some(slot.clone()))
            } else {
                *slot = value;
                (None, None)
            }
        };
        self.revision += 1;
        self.dirty.push(path.clone());
        if let (Some(before), Some(after)) = (before, after) {
            self.record(path, before, after);
        }
        true
    }

    pub fn modify(&mut self, path: &Path, change: impl FnOnce(&mut Value)) -> bool {
        let recording = self.transaction_active();
        let (before, after) = {
            let slot = slot_mut(&mut self.root, path);
            let before = slot.clone();
            change(slot);
            if matches!(before, Value::RichText(_)) && matches!(slot, Value::Text(_)) {
                *slot = merge_value(&before, slot.clone());
            }
            if *slot == before {
                return false;
            }
            (recording.then_some(before), slot.clone())
        };
        self.revision += 1;
        self.dirty.push(path.clone());
        if let Some(before) = before {
            self.record(path, before, after);
        }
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

    #[test]
    fn transactions_group_mutations_and_rewind_replay_in_order() {
        let mut store = store();
        let count = Path::parse("count");
        let name = Path::parse("user.name");
        store.begin_transaction("increment");
        assert!(store.set(&count, Value::Int(2)));
        store.begin_transaction("nested");
        assert!(store.set(&name, Value::Text("grace".into())));
        assert!(store.set(&count, Value::Int(3)));
        store.commit_transaction();
        assert!(store.transaction_active());
        store.commit_transaction();
        assert!(!store.transaction_active());
        assert_eq!(store.undo_label(), Some("increment"));
        assert_eq!(store.undo(), Some("increment".into()));
        assert_eq!(store.expect(&count).as_int(), 1);
        assert_eq!(store.expect(&name).as_text(), "ada");
        assert_eq!(store.redo(), Some("increment".into()));
        assert_eq!(store.expect(&count).as_int(), 3);
        assert_eq!(store.expect(&name).as_text(), "grace");
        store.begin_transaction("replace");
        assert!(store.set(&count, Value::Int(9)));
        store.commit_transaction();
        assert!(!store.can_redo());
        assert_eq!(store.undo(), Some("replace".into()));
        assert_eq!(store.expect(&count).as_int(), 3);
        let tags = Path::parse("user.tags");
        let original = store.expect(&tags).clone();
        store.begin_transaction("reorder tags");
        store.modify(&tags, |value| {
            *value = Value::List(value.as_list().iter().rev().cloned().collect());
        });
        store.commit_transaction();
        let reversed = Value::List(original.as_list().iter().rev().cloned().collect());
        assert_eq!(store.expect(&tags), &reversed);
        assert_eq!(store.undo(), Some("reorder tags".into()));
        assert_eq!(store.expect(&tags), &original);
        assert_eq!(store.redo(), Some("reorder tags".into()));
        assert_ne!(store.expect(&tags), &original);
    }

    #[test]
    fn coalesced_transactions_merge_until_a_barrier_or_rewind() {
        let mut store = store();
        let count = Path::parse("count");
        let name = Path::parse("user.name");
        store.begin_coalesced_transaction("Edit", "note:a");
        assert!(store.set(&count, Value::Int(2)));
        store.commit_transaction();
        store.begin_coalesced_transaction("Edit", "note:a");
        assert!(store.set(&count, Value::Int(3)));
        assert!(store.set(&name, Value::Text("grace".into())));
        store.commit_transaction();
        assert_eq!(store.undo_label(), Some("Edit"));
        assert_eq!(store.undo(), Some("Edit".into()));
        assert_eq!(store.expect(&count).as_int(), 1);
        assert_eq!(store.expect(&name).as_text(), "ada");
        assert_eq!(store.redo(), Some("Edit".into()));
        assert_eq!(store.expect(&count).as_int(), 3);
        assert_eq!(store.expect(&name).as_text(), "grace");
        store.begin_coalesced_transaction("Edit", "note:a");
        assert!(store.set(&count, Value::Int(7)));
        store.commit_transaction();
        assert_eq!(store.undo(), Some("Edit".into()));
        assert_eq!(store.expect(&count).as_int(), 3);
        store.begin_transaction("Bump");
        assert!(store.set(&count, Value::Int(4)));
        store.commit_transaction();
        store.begin_coalesced_transaction("Edit", "note:a");
        assert!(store.set(&count, Value::Int(5)));
        store.commit_transaction();
        assert_eq!(store.undo(), Some("Edit".into()));
        assert_eq!(store.expect(&count).as_int(), 4);
        assert_eq!(store.undo(), Some("Bump".into()));
        assert_eq!(store.expect(&count).as_int(), 3);
    }
}
