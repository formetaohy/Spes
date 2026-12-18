use spes_data::{Path, Scope, Store, Value, resolve_path, resolve_value};
use toml::Value as Toml;

#[derive(Clone, Debug, PartialEq)]
pub enum ValueExpr {
    Literal(Value),
    Path(Path),
}

impl ValueExpr {
    fn parse(value: &Toml) -> Self {
        match value {
            Toml::String(text)
                if text.starts_with('{') && text.ends_with('}') && text.len() >= 2 =>
            {
                Self::Path(Path::parse(&text[1..text.len() - 1]))
            }
            other => Self::Literal(Value::from_toml(other.clone())),
        }
    }

    fn resolve(&self, store: &Store, scope: Option<&Scope>) -> Value {
        match self {
            Self::Literal(value) => value.clone(),
            Self::Path(path) => resolve_value(store, path, scope).into_owned(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ActionOp {
    Set { path: Path, value: ValueExpr },
    Toggle { path: Path },
    Add { path: Path, by: Value },
    Emit { machine: String, event: String },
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
            Self::Emit { .. } => {
                panic!("a machine emission requires the document machine registry")
            }
        }
    }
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
