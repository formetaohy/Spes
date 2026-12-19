use crate::expression::Expression;
use crate::path::Path;
use crate::scope::{Scope, path_dependencies, resolve_value};
use crate::store::Store;
use crate::value::Value;
use spes_locale::{Length, MessageArg, validate_argument_name, validate_message_id};

#[derive(Clone, Copy, Debug, PartialEq)]
enum ValueFilter {
    Date(Length),
    Time(Length),
    DateTime(Length),
    Number,
}

#[derive(Clone, Debug, PartialEq)]
struct FormattedBinding {
    path: Path,
    filter: ValueFilter,
}

#[derive(Clone, Debug, PartialEq)]
struct MessageBinding {
    key: String,
    arguments: Vec<(String, Path)>,
}

#[derive(Clone, Debug, PartialEq)]
enum Part {
    Literal(String),
    Binding(Path),
    Expression(Expression),
    Formatted(FormattedBinding),
    Message(MessageBinding),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Template {
    parts: Vec<Part>,
}

impl Template {
    pub fn literal(text: impl Into<String>) -> Self {
        Self {
            parts: vec![Part::Literal(text.into())],
        }
    }

    pub fn parse(text: &str) -> Self {
        let mut parts = Vec::new();
        let mut literal = String::new();
        let mut characters = text.chars().peekable();
        while let Some(character) = characters.next() {
            match character {
                '{' if characters.peek() == Some(&'{') => {
                    characters.next();
                    literal.push('{');
                }
                '}' if characters.peek() == Some(&'}') => {
                    characters.next();
                    literal.push('}');
                }
                '{' => {
                    if !literal.is_empty() {
                        parts.push(Part::Literal(std::mem::take(&mut literal)));
                    }
                    let mut content = String::new();
                    let mut closed = false;
                    for inner in characters.by_ref() {
                        if inner == '}' {
                            closed = true;
                            break;
                        }
                        assert!(
                            inner != '{',
                            "template {text:?} nests an opening brace inside a binding"
                        );
                        content.push(inner);
                    }
                    assert!(closed, "template {text:?} has an unclosed binding");
                    parts.push(parse_part(&content, text));
                }
                '}' => panic!("template {text:?} has an unmatched closing brace"),
                _ => literal.push(character),
            }
        }
        if !literal.is_empty() {
            parts.push(Part::Literal(literal));
        }
        Self { parts }
    }

    pub fn resolve(&self, store: &Store) -> String {
        self.resolve_scoped(store, None)
    }

    pub fn resolve_scoped(&self, store: &Store, scope: Option<&Scope>) -> String {
        let mut output = String::new();
        for part in &self.parts {
            match part {
                Part::Literal(text) => output.push_str(text),
                Part::Binding(path) => {
                    output.push_str(&resolve_value(store, path, scope).display_text());
                }
                Part::Expression(expression) => {
                    output.push_str(&expression.evaluate(store, scope).display_text());
                }
                Part::Formatted(formatted) => {
                    let value = resolve_value(store, &formatted.path, scope);
                    output.push_str(&format_value(
                        store,
                        &value,
                        formatted.filter,
                        &formatted.path,
                    ));
                }
                Part::Message(message) => {
                    let arguments: Vec<(String, MessageArg)> = message
                        .arguments
                        .iter()
                        .map(|(name, path)| {
                            let value = resolve_value(store, path, scope).into_owned();
                            (name.clone(), message_argument(value))
                        })
                        .collect();
                    output.push_str(&store.localizer().format_message(&message.key, &arguments));
                }
            }
        }
        output
    }

    pub fn dependencies(&self) -> Vec<Path> {
        self.dependencies_scoped(None)
    }

    pub fn dependencies_scoped(&self, scope: Option<&Scope>) -> Vec<Path> {
        self.parts
            .iter()
            .flat_map(|part| match part {
                Part::Literal(_) => Vec::new(),
                Part::Binding(path) => path_dependencies(path, scope),
                Part::Expression(expression) => expression.dependencies_scoped(scope),
                Part::Formatted(formatted) => path_dependencies(&formatted.path, scope),
                Part::Message(message) => message
                    .arguments
                    .iter()
                    .flat_map(|(_, path)| path_dependencies(path, scope))
                    .collect(),
            })
            .collect()
    }

    pub fn single_binding(&self) -> Option<&Path> {
        match self.parts.as_slice() {
            [Part::Binding(path)] => Some(path),
            _ => None,
        }
    }
}

fn parse_part(content: &str, template: &str) -> Part {
    let trimmed = content.trim();
    if let Some(expression) = trimmed.strip_prefix('=') {
        return Part::Expression(Expression::parse(expression));
    }
    if let Some(message) = trimmed.strip_prefix('@') {
        return parse_message(message, template);
    }
    let mut filters = trimmed.split('|');
    let path_text = filters.next().expect("a binding has a path");
    let path = Path::parse(path_text);
    let Some(filter_text) = filters.next() else {
        return Part::Binding(path);
    };
    assert!(
        filters.next().is_none(),
        "template {template:?} applies at most one filter to a binding"
    );
    let (name, argument) = match filter_text.split_once(':') {
        Some((name, argument)) => (name, Some(argument)),
        None => (filter_text, None),
    };
    let filter = match (name, argument) {
        ("number", None) => ValueFilter::Number,
        ("date", argument) => ValueFilter::Date(parse_length(argument)),
        ("time", argument) => ValueFilter::Time(match argument {
            Some(argument) => Length::parse(argument),
            None => Length::Short,
        }),
        ("datetime", argument) => ValueFilter::DateTime(parse_length(argument)),
        _ => panic!("template {template:?} uses unknown filter {filter_text:?}"),
    };
    Part::Formatted(FormattedBinding { path, filter })
}

fn parse_length(argument: Option<&str>) -> Length {
    match argument {
        Some(argument) => Length::parse(argument),
        None => Length::Medium,
    }
}

fn parse_message(content: &str, template: &str) -> Part {
    let mut tokens = content.split_whitespace();
    let key = tokens
        .next()
        .unwrap_or_else(|| panic!("template {template:?} names a message identifier"));
    validate_message_id(key);
    let arguments = tokens
        .map(|token| {
            let (name, path) = token.split_once('=').unwrap_or_else(|| {
                panic!("template {template:?} message argument {token:?} uses name=path")
            });
            validate_argument_name(name);
            assert!(
                !path.is_empty(),
                "template {template:?} message argument {name:?} binds a path"
            );
            (name.to_string(), Path::parse(path))
        })
        .collect();
    Part::Message(MessageBinding {
        key: key.to_string(),
        arguments,
    })
}

fn message_argument(value: Value) -> MessageArg {
    match value {
        Value::Int(number) => MessageArg::Integer(number),
        Value::Float(number) => MessageArg::Float(number),
        Value::Text(text) => MessageArg::Text(text),
        Value::Bool(flag) => MessageArg::Text(flag.to_string()),
        Value::Null => MessageArg::Text(String::new()),
        Value::Date(_) | Value::Time(_) | Value::DateTime(_) => {
            MessageArg::Text(value.display_text())
        }
        Value::RichText(_) | Value::RichDocument(_) | Value::List(_) | Value::Table(_) => {
            panic!("a message argument is a scalar value, found {value:?}")
        }
    }
}

fn format_value(store: &Store, value: &Value, filter: ValueFilter, path: &Path) -> String {
    let localizer = store.localizer();
    match (filter, value) {
        (ValueFilter::Date(length), Value::Date(date)) => localizer.format_date(*date, length),
        (ValueFilter::Date(length), Value::DateTime(datetime)) => {
            localizer.format_date(datetime.date(), length)
        }
        (ValueFilter::Time(length), Value::Time(time)) => localizer.format_time(*time, length),
        (ValueFilter::Time(length), Value::DateTime(datetime)) => {
            localizer.format_time(datetime.time(), length)
        }
        (ValueFilter::DateTime(length), Value::DateTime(datetime)) => {
            localizer.format_datetime(datetime.date(), datetime.time(), length)
        }
        (ValueFilter::Number, Value::Int(number)) => localizer.format_number(*number),
        (ValueFilter::Number, Value::Float(number)) => localizer.format_float(*number),
        (filter, value) => {
            panic!("the template filter {filter:?} at {path} cannot format the value {value:?}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::Value;
    use spes_locale::{Catalog, Locale, Localizer};
    use std::rc::Rc;

    fn store() -> Store {
        Store::new(Value::parse_toml(
            r#"
            user = { name = "ada" }
            count = 3
            "#,
        ))
    }

    #[test]
    fn resolves_paths_and_escapes() {
        let template = Template::parse("{{literal}} {user.name} has {count} items");
        assert_eq!(template.resolve(&store()), "{literal} ada has 3 items");
        assert_eq!(
            template.dependencies(),
            vec![Path::parse("user.name"), Path::parse("count")]
        );
    }

    #[test]
    fn formats_numbers_dates_and_messages() {
        let mut catalog = Catalog::new(Locale::parse("en-US"));
        catalog.insert_message(
            Locale::parse("en-US"),
            "items",
            "{ $count ->\n[one] { $count } item\n*[other] { $count } items\n}",
        );
        let mut store = Store::new(Value::parse_toml(
            r#"
            count = 1234
            date = 2026-01-15
            "#,
        ));
        store.set_localizer(Rc::new(Localizer::new(&catalog, Locale::parse("en-US"))));
        assert_eq!(Template::parse("{count|number}").resolve(&store), "1,234");
        assert_eq!(
            Template::parse("{date|date:long}").resolve(&store),
            "January 15, 2026"
        );
        assert_eq!(
            Template::parse("{@items count=count}").resolve(&store),
            "1234 items"
        );
        assert_eq!(
            Template::parse("{@items count=count}").dependencies(),
            vec![Path::parse("count")]
        );
    }

    #[test]
    fn resolves_expressions_and_tracks_dependencies() {
        let store = store();
        let template = Template::parse("{= count * 2 + 1} for {= upper(user.name)}");
        assert_eq!(template.resolve(&store), "7 for ADA");
        assert_eq!(
            template.dependencies(),
            vec![Path::parse("count"), Path::parse("user.name")]
        );
    }

    #[test]
    #[should_panic(expected = "unclosed binding")]
    fn rejects_unclosed_binding() {
        Template::parse("hello {user.name");
    }

    #[test]
    #[should_panic(expected = "does not exist")]
    fn rejects_missing_path() {
        Template::parse("{missing.path}").resolve(&store());
    }
}
