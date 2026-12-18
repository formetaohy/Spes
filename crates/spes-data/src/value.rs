use crate::path::Segment;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    List(Vec<Value>),
    Table(BTreeMap<String, Value>),
}

impl Value {
    pub fn from_toml(value: toml::Value) -> Self {
        match value {
            toml::Value::String(text) => Self::Text(text),
            toml::Value::Integer(number) => Self::Int(number),
            toml::Value::Float(number) => Self::Float(number),
            toml::Value::Boolean(flag) => Self::Bool(flag),
            toml::Value::Datetime(datetime) => {
                panic!("a datetime value is not supported in UI data: {datetime}")
            }
            toml::Value::Array(items) => {
                Self::List(items.into_iter().map(Self::from_toml).collect())
            }
            toml::Value::Table(table) => Self::Table(
                table
                    .into_iter()
                    .map(|(key, value)| (key, Self::from_toml(value)))
                    .collect(),
            ),
        }
    }

    pub fn parse_toml(text: &str) -> Self {
        let parsed: toml::Value = toml::from_str(text).expect("the TOML source is valid");
        Self::from_toml(parsed)
    }

    pub fn as_bool(&self) -> bool {
        match self {
            Self::Bool(flag) => *flag,
            other => panic!("expected a bool value, found {other:?}"),
        }
    }

    pub fn as_int(&self) -> i64 {
        match self {
            Self::Int(number) => *number,
            other => panic!("expected an integer value, found {other:?}"),
        }
    }

    pub fn as_float(&self) -> f64 {
        match self {
            Self::Float(number) => *number,
            Self::Int(number) => *number as f64,
            other => panic!("expected a number value, found {other:?}"),
        }
    }

    pub fn as_text(&self) -> &str {
        match self {
            Self::Text(text) => text,
            other => panic!("expected a text value, found {other:?}"),
        }
    }

    pub fn as_list(&self) -> &[Value] {
        match self {
            Self::List(items) => items,
            other => panic!("expected a list value, found {other:?}"),
        }
    }

    pub fn as_table(&self) -> &BTreeMap<String, Value> {
        match self {
            Self::Table(table) => table,
            other => panic!("expected a table value, found {other:?}"),
        }
    }

    pub fn as_table_mut(&mut self) -> &mut BTreeMap<String, Value> {
        match self {
            Self::Table(table) => table,
            other => panic!("expected a table value, found {other:?}"),
        }
    }

    pub fn display_text(&self) -> String {
        match self {
            Self::Null => String::new(),
            Self::Bool(flag) => flag.to_string(),
            Self::Int(number) => number.to_string(),
            Self::Float(number) => number.to_string(),
            Self::Text(text) => text.clone(),
            Self::List(_) | Self::Table(_) => {
                panic!("a composite value has no display text: {self:?}")
            }
        }
    }

    pub fn get(&self, segment: &Segment) -> Option<&Value> {
        match (self, segment) {
            (Self::Table(table), Segment::Key(key)) => table.get(key),
            (Self::List(items), Segment::Index(index)) => items.get(*index),
            _ => None,
        }
    }

    pub fn get_mut(&mut self, segment: &Segment) -> Option<&mut Value> {
        match (self, segment) {
            (Self::Table(table), Segment::Key(key)) => table.get_mut(key),
            (Self::List(items), Segment::Index(index)) => items.get_mut(*index),
            _ => None,
        }
    }
}
