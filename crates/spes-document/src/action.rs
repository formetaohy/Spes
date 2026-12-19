use spes_data::{Expression, Path, Scope, Store, Value, resolve_path, resolve_value};
use toml::Value as Toml;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Command {
    Undo,
    Redo,
    SelectAll,
    Copy,
    Cut,
    Paste,
    Submit,
    FindNext,
    FindPrevious,
    Bold,
    Italic,
    Underline,
    Strikethrough,
    ClearFormatting,
    Paragraph,
    Heading(u8),
    BulletList,
    NumberedList,
    Quote,
    CodeBlock,
    AlignLeft,
    AlignCenter,
    AlignRight,
    AlignJustify,
    AlignDefault,
    IndentList,
    OutdentList,
    InsertTable { rows: usize, columns: usize },
    TableRowAbove,
    TableRowBelow,
    TableColumnBefore,
    TableColumnAfter,
    TableRemoveRow,
    TableRemoveColumn,
    TableToggleHeader,
    TableColumnAlignLeft,
    TableColumnAlignCenter,
    TableColumnAlignRight,
    TableColumnAlignDefault,
}

impl Command {
    pub fn parse(name: &str) -> Option<Self> {
        if let Some(level) = name.strip_prefix("heading_") {
            let level = level.parse::<u8>().ok()?;
            return (1..=6).contains(&level).then_some(Self::Heading(level));
        }
        if let Some(dimensions) = name.strip_prefix("insert_table_") {
            let (rows, columns) = dimensions.split_once('x')?;
            let rows = rows.parse::<usize>().ok()?;
            let columns = columns.parse::<usize>().ok()?;
            if rows == 0 || columns == 0 {
                return None;
            }
            return Some(Self::InsertTable { rows, columns });
        }
        match name {
            "undo" => Some(Self::Undo),
            "redo" => Some(Self::Redo),
            "select_all" => Some(Self::SelectAll),
            "copy" => Some(Self::Copy),
            "cut" => Some(Self::Cut),
            "paste" => Some(Self::Paste),
            "submit" => Some(Self::Submit),
            "find_next" => Some(Self::FindNext),
            "find_previous" => Some(Self::FindPrevious),
            "bold" => Some(Self::Bold),
            "italic" => Some(Self::Italic),
            "underline" => Some(Self::Underline),
            "strikethrough" => Some(Self::Strikethrough),
            "clear_formatting" => Some(Self::ClearFormatting),
            "paragraph" => Some(Self::Paragraph),
            "bullet_list" => Some(Self::BulletList),
            "numbered_list" => Some(Self::NumberedList),
            "quote" => Some(Self::Quote),
            "code_block" => Some(Self::CodeBlock),
            "align_left" => Some(Self::AlignLeft),
            "align_center" => Some(Self::AlignCenter),
            "align_right" => Some(Self::AlignRight),
            "align_justify" => Some(Self::AlignJustify),
            "align_default" => Some(Self::AlignDefault),
            "indent_list" => Some(Self::IndentList),
            "outdent_list" => Some(Self::OutdentList),
            "table_row_above" => Some(Self::TableRowAbove),
            "table_row_below" => Some(Self::TableRowBelow),
            "table_column_before" => Some(Self::TableColumnBefore),
            "table_column_after" => Some(Self::TableColumnAfter),
            "table_remove_row" => Some(Self::TableRemoveRow),
            "table_remove_column" => Some(Self::TableRemoveColumn),
            "table_toggle_header" => Some(Self::TableToggleHeader),
            "table_column_align_left" => Some(Self::TableColumnAlignLeft),
            "table_column_align_center" => Some(Self::TableColumnAlignCenter),
            "table_column_align_right" => Some(Self::TableColumnAlignRight),
            "table_column_align_default" => Some(Self::TableColumnAlignDefault),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Undo => "undo",
            Self::Redo => "redo",
            Self::SelectAll => "select_all",
            Self::Copy => "copy",
            Self::Cut => "cut",
            Self::Paste => "paste",
            Self::Submit => "submit",
            Self::FindNext => "find_next",
            Self::FindPrevious => "find_previous",
            Self::Bold => "bold",
            Self::Italic => "italic",
            Self::Underline => "underline",
            Self::Strikethrough => "strikethrough",
            Self::ClearFormatting => "clear_formatting",
            Self::Paragraph => "paragraph",
            Self::Heading(_) => "heading",
            Self::BulletList => "bullet_list",
            Self::NumberedList => "numbered_list",
            Self::Quote => "quote",
            Self::CodeBlock => "code_block",
            Self::AlignLeft => "align_left",
            Self::AlignCenter => "align_center",
            Self::AlignRight => "align_right",
            Self::AlignJustify => "align_justify",
            Self::AlignDefault => "align_default",
            Self::IndentList => "indent_list",
            Self::OutdentList => "outdent_list",
            Self::InsertTable { .. } => "insert_table",
            Self::TableRowAbove => "table_row_above",
            Self::TableRowBelow => "table_row_below",
            Self::TableColumnBefore => "table_column_before",
            Self::TableColumnAfter => "table_column_after",
            Self::TableRemoveRow => "table_remove_row",
            Self::TableRemoveColumn => "table_remove_column",
            Self::TableToggleHeader => "table_toggle_header",
            Self::TableColumnAlignLeft => "table_column_align_left",
            Self::TableColumnAlignCenter => "table_column_align_center",
            Self::TableColumnAlignRight => "table_column_align_right",
            Self::TableColumnAlignDefault => "table_column_align_default",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Command;

    #[test]
    fn editing_commands_parse_names_and_parameters() {
        assert_eq!(Command::parse("bold"), Some(Command::Bold));
        assert_eq!(Command::parse("heading_3"), Some(Command::Heading(3)));
        assert_eq!(Command::parse("heading_0"), None);
        assert_eq!(Command::parse("heading_7"), None);
        assert_eq!(
            Command::parse("insert_table_3x2"),
            Some(Command::InsertTable {
                rows: 3,
                columns: 2
            })
        );
        assert_eq!(Command::parse("insert_table_0x2"), None);
        assert_eq!(Command::parse("insert_table_3"), None);
        assert_eq!(
            Command::parse("table_column_align_center"),
            Some(Command::TableColumnAlignCenter)
        );
        assert!(Command::parse("missing").is_none());
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ValueExpr {
    Literal(Value),
    Path(Path),
    Expression(Expression),
}

impl ValueExpr {
    fn parse(value: &Toml) -> Self {
        match value {
            Toml::String(text)
                if text.starts_with('{') && text.ends_with('}') && text.len() >= 2 =>
            {
                let inner = &text[1..text.len() - 1];
                match inner.trim_start().strip_prefix('=') {
                    Some(expression) => Self::Expression(Expression::parse(expression)),
                    None => Self::Path(Path::parse(inner)),
                }
            }
            other => Self::Literal(Value::from_toml(other.clone())),
        }
    }

    fn resolve(&self, store: &Store, scope: Option<&Scope>) -> Value {
        match self {
            Self::Literal(value) => value.clone(),
            Self::Path(path) => resolve_value(store, path, scope).into_owned(),
            Self::Expression(expression) => expression.evaluate(store, scope),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ActionOp {
    Set {
        path: Path,
        value: ValueExpr,
    },
    Toggle {
        path: Path,
    },
    Add {
        path: Path,
        by: Value,
    },
    Push {
        path: Path,
        value: ValueExpr,
    },
    Insert {
        path: Path,
        index: ValueExpr,
        value: ValueExpr,
    },
    Remove {
        path: Path,
        index: ValueExpr,
    },
    Move {
        path: Path,
        from: ValueExpr,
        to: ValueExpr,
    },
    Clear {
        path: Path,
    },
    Emit {
        machine: String,
        event: String,
    },
    RestartTimer {
        timer: String,
    },
}

impl ActionOp {
    pub fn apply(&self, store: &mut Store, scope: Option<&Scope>) -> bool {
        match self {
            Self::Set { path, value } => {
                let target = resolve_path(path, scope);
                let next = value.resolve(store, scope);
                store.set(&target, next)
            }
            Self::Toggle { path } => {
                let target = resolve_path(path, scope);
                let current = store.expect(&target).as_bool();
                store.set(&target, Value::Bool(!current))
            }
            Self::Add { path, by } => {
                let target = resolve_path(path, scope);
                let current = store.expect(&target).clone();
                let next = match (&current, by) {
                    (Value::Int(left), Value::Int(right)) => Value::Int(left + right),
                    (Value::Float(left), Value::Float(right)) => Value::Float(left + right),
                    (Value::Int(left), Value::Float(right)) => Value::Float(*left as f64 + right),
                    (Value::Float(left), Value::Int(right)) => Value::Float(left + *right as f64),
                    _ => panic!("add expects numeric data at {target}"),
                };
                store.set(&target, next)
            }
            Self::Push { path, value } => {
                let target = resolve_path(path, scope);
                let item = value.resolve(store, scope);
                store.modify(&target, |slot| {
                    let Value::List(items) = slot else {
                        panic!("push expects a list at {target}, found {slot:?}");
                    };
                    items.push(item);
                })
            }
            Self::Insert { path, index, value } => {
                let target = resolve_path(path, scope);
                let position = resolve_index(&index.resolve(store, scope), &target);
                let item = value.resolve(store, scope);
                store.modify(&target, |slot| {
                    let Value::List(items) = slot else {
                        panic!("insert expects a list at {target}, found {slot:?}");
                    };
                    assert!(
                        position <= items.len(),
                        "insert index {position} exceeds list length {} at {target}",
                        items.len()
                    );
                    items.insert(position, item);
                })
            }
            Self::Remove { path, index } => {
                let target = resolve_path(path, scope);
                let position = resolve_index(&index.resolve(store, scope), &target);
                store.modify(&target, |slot| {
                    let Value::List(items) = slot else {
                        panic!("remove expects a list at {target}, found {slot:?}");
                    };
                    assert!(
                        position < items.len(),
                        "remove index {position} is outside list length {} at {target}",
                        items.len()
                    );
                    items.remove(position);
                })
            }
            Self::Move { path, from, to } => {
                let target = resolve_path(path, scope);
                let from = resolve_index(&from.resolve(store, scope), &target);
                let to = resolve_index(&to.resolve(store, scope), &target);
                store.modify(&target, |slot| {
                    let Value::List(items) = slot else {
                        panic!("move expects a list at {target}, found {slot:?}");
                    };
                    assert!(
                        from < items.len(),
                        "move source index {from} is outside list length {} at {target}",
                        items.len()
                    );
                    assert!(
                        to < items.len(),
                        "move destination index {to} is outside list length {} at {target}",
                        items.len()
                    );
                    if from != to {
                        let item = items.remove(from);
                        items.insert(to, item);
                    }
                })
            }
            Self::Clear { path } => {
                let target = resolve_path(path, scope);
                store.modify(&target, |slot| {
                    let Value::List(items) = slot else {
                        panic!("clear expects a list at {target}, found {slot:?}");
                    };
                    items.clear();
                })
            }
            Self::Emit { .. } => {
                panic!("a machine emission requires the document machine registry")
            }
            Self::RestartTimer { .. } => {
                panic!("a timer restart requires the UI timer registry")
            }
        }
    }
}

fn resolve_index(value: &Value, path: &Path) -> usize {
    let Value::Int(index) = value else {
        panic!("a list index for {path} is an integer, found {value:?}");
    };
    usize::try_from(*index)
        .unwrap_or_else(|_| panic!("a list index for {path} is non-negative, found {index}"))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    operations: Vec<ActionOp>,
}

impl Action {
    pub fn operations(&self) -> &[ActionOp] {
        &self.operations
    }
}

pub fn parse_action(table: &toml::map::Map<String, Toml>) -> Action {
    let mut operations = Vec::new();
    if let Some(ops) = table.get("ops") {
        assert!(
            table.len() == 1,
            "an action with an ops array cannot declare other operations"
        );
        let items = ops.as_array().expect("action ops is an array of tables");
        for item in items {
            let entry = item.as_table().expect("an action op is a table");
            assert_eq!(
                entry.len(),
                1,
                "an action op table declares exactly one operation"
            );
            let (name, value) = entry.iter().next().expect("the op table has an entry");
            operations.push(parse_op(name, value));
        }
    } else {
        for (name, value) in table {
            operations.push(parse_op(name, value));
        }
    }
    Action { operations }
}

fn parse_op(name: &str, value: &Toml) -> ActionOp {
    match name {
        "toggle" => ActionOp::Toggle {
            path: parse_path(value),
        },
        "set" => {
            let table = value.as_table().expect("a set operation is a table");
            for key in table.keys() {
                assert!(
                    matches!(key.as_str(), "path" | "value"),
                    "unknown set property {key:?}"
                );
            }
            let path = parse_path(table.get("path").expect("a set operation defines a path"));
            let value =
                ValueExpr::parse(table.get("value").expect("a set operation defines a value"));
            ActionOp::Set { path, value }
        }
        "add" => {
            let table = value.as_table().expect("an add operation is a table");
            for key in table.keys() {
                assert!(
                    matches!(key.as_str(), "path" | "by"),
                    "unknown add property {key:?}"
                );
            }
            let path = parse_path(table.get("path").expect("an add operation defines a path"));
            let by = match table
                .get("by")
                .expect("an add operation defines the increment")
            {
                Toml::Integer(number) => Value::Int(*number),
                Toml::Float(number) => Value::Float(*number),
                other => panic!("an add increment is a number, found {other:?}"),
            };
            ActionOp::Add { path, by }
        }
        "push" => {
            let table = value.as_table().expect("a push operation is a table");
            for key in table.keys() {
                assert!(
                    matches!(key.as_str(), "path" | "value"),
                    "unknown push property {key:?}"
                );
            }
            let path = parse_path(table.get("path").expect("a push operation defines a path"));
            let item = ValueExpr::parse(
                table
                    .get("value")
                    .expect("a push operation defines a value"),
            );
            ActionOp::Push { path, value: item }
        }
        "insert" => {
            let table = value.as_table().expect("an insert operation is a table");
            for key in table.keys() {
                assert!(
                    matches!(key.as_str(), "path" | "index" | "value"),
                    "unknown insert property {key:?}"
                );
            }
            let path = parse_path(
                table
                    .get("path")
                    .expect("an insert operation defines a path"),
            );
            let index = ValueExpr::parse(
                table
                    .get("index")
                    .expect("an insert operation defines an index"),
            );
            let item = ValueExpr::parse(
                table
                    .get("value")
                    .expect("an insert operation defines a value"),
            );
            ActionOp::Insert {
                path,
                index,
                value: item,
            }
        }
        "remove" => {
            let table = value.as_table().expect("a remove operation is a table");
            for key in table.keys() {
                assert!(
                    matches!(key.as_str(), "path" | "index"),
                    "unknown remove property {key:?}"
                );
            }
            let path = parse_path(
                table
                    .get("path")
                    .expect("a remove operation defines a path"),
            );
            let index = ValueExpr::parse(
                table
                    .get("index")
                    .expect("a remove operation defines an index"),
            );
            ActionOp::Remove { path, index }
        }
        "move" => {
            let table = value.as_table().expect("a move operation is a table");
            for key in table.keys() {
                assert!(
                    matches!(key.as_str(), "path" | "from" | "to"),
                    "unknown move property {key:?}"
                );
            }
            let path = parse_path(table.get("path").expect("a move operation defines a path"));
            let from = ValueExpr::parse(
                table
                    .get("from")
                    .expect("a move operation defines a source index"),
            );
            let to = ValueExpr::parse(
                table
                    .get("to")
                    .expect("a move operation defines a destination index"),
            );
            ActionOp::Move { path, from, to }
        }
        "clear" => {
            let table = value.as_table().expect("a clear operation is a table");
            for key in table.keys() {
                assert!(
                    matches!(key.as_str(), "path"),
                    "unknown clear property {key:?}"
                );
            }
            let path = parse_path(table.get("path").expect("a clear operation defines a path"));
            ActionOp::Clear { path }
        }
        "emit" => {
            let table = value.as_table().expect("an emit operation is a table");
            for key in table.keys() {
                assert!(
                    matches!(key.as_str(), "machine" | "event"),
                    "unknown emit property {key:?}"
                );
            }
            let machine = table
                .get("machine")
                .expect("an emit operation defines a machine")
                .as_str()
                .expect("an emit machine is a string")
                .to_string();
            let event = table
                .get("event")
                .expect("an emit operation defines an event")
                .as_str()
                .expect("an emit event is a string")
                .to_string();
            ActionOp::Emit { machine, event }
        }
        "restart_timer" => {
            let table = value
                .as_table()
                .expect("a restart_timer operation is a table");
            for key in table.keys() {
                assert!(
                    matches!(key.as_str(), "timer"),
                    "unknown restart_timer property {key:?}"
                );
            }
            let timer = table
                .get("timer")
                .expect("a restart_timer operation names a timer")
                .as_str()
                .expect("a restart_timer timer name is a string");
            assert!(
                !timer.is_empty(),
                "a restart_timer operation names a non-empty timer"
            );
            ActionOp::RestartTimer {
                timer: timer.to_string(),
            }
        }
        other => panic!("unknown action operation {other:?}"),
    }
}

fn parse_path(value: &Toml) -> Path {
    Path::parse(
        value
            .as_str()
            .expect("an action path is a string of the form a.b"),
    )
}
