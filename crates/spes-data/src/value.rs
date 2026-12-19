use crate::document::{RichDocument, parse_rich_document};
use crate::path::Segment;
use crate::rich::{RichText, RichTextSpan};
use crate::temporal::{DateTime, format_date, format_datetime, format_time, from_toml_datetime};
use std::collections::BTreeMap;
use time::{Date, Time};

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    Date(Date),
    Time(Time),
    DateTime(DateTime),
    RichText(RichText),
    RichDocument(RichDocument),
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
            toml::Value::Datetime(datetime) => from_toml_datetime(datetime),
            toml::Value::Array(items) => {
                Self::List(items.into_iter().map(Self::from_toml).collect())
            }
            toml::Value::Table(table) => {
                if let Some(rich) = parse_rich_text(&table) {
                    return Self::RichText(rich);
                }
                if let Some(document) = parse_rich_document(&table) {
                    return Self::RichDocument(document);
                }
                Self::Table(
                    table
                        .into_iter()
                        .map(|(key, value)| (key, Self::from_toml(value)))
                        .collect(),
                )
            }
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
            Self::RichText(rich) => rich.text(),
            other => panic!("expected a text value, found {other:?}"),
        }
    }

    pub fn as_date(&self) -> Date {
        match self {
            Self::Date(date) => *date,
            other => panic!("expected a date value, found {other:?}"),
        }
    }

    pub fn as_time(&self) -> Time {
        match self {
            Self::Time(time) => *time,
            other => panic!("expected a time value, found {other:?}"),
        }
    }

    pub fn as_date_time(&self) -> DateTime {
        match self {
            Self::DateTime(datetime) => *datetime,
            other => panic!("expected a datetime value, found {other:?}"),
        }
    }

    pub fn as_rich_text(&self) -> &RichText {
        match self {
            Self::RichText(rich) => rich,
            other => panic!("expected a rich text value, found {other:?}"),
        }
    }

    pub fn as_document(&self) -> &RichDocument {
        match self {
            Self::RichDocument(document) => document,
            other => panic!("expected a rich document value, found {other:?}"),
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
            Self::Date(date) => format_date(*date),
            Self::Time(time) => format_time(*time),
            Self::DateTime(datetime) => format_datetime(*datetime),
            Self::RichText(rich) => rich.text().to_string(),
            Self::RichDocument(document) => document.plain_text(),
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

fn parse_rich_text(table: &toml::map::Map<String, toml::Value>) -> Option<RichText> {
    if table.len() != 2 || !table.contains_key("text") || !table.contains_key("spans") {
        return None;
    }
    let text = table
        .get("text")
        .and_then(toml::Value::as_str)
        .expect("rich text data has a text string")
        .to_string();
    let items = table
        .get("spans")
        .and_then(toml::Value::as_array)
        .expect("rich text data has a spans array");
    let mut spans = Vec::with_capacity(items.len());
    for item in items {
        let span = item.as_table().expect("a rich text span is a table");
        let start = usize::try_from(
            span.get("start")
                .and_then(toml::Value::as_integer)
                .expect("a rich text span has a start character index"),
        )
        .expect("a rich text span start is non-negative");
        let end = usize::try_from(
            span.get("end")
                .and_then(toml::Value::as_integer)
                .expect("a rich text span has an end character index"),
        )
        .expect("a rich text span end is non-negative");
        let mut style = BTreeMap::new();
        for (key, value) in span {
            if key == "start" || key == "end" {
                continue;
            }
            style.insert(key.clone(), Value::from_toml(value.clone()));
        }
        spans.push(RichTextSpan::new(start, end, style));
    }
    Some(RichText::new(text, spans))
}
