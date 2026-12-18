use crate::path::Path;
use crate::scope::{Scope, path_dependencies, resolve_value};
use crate::store::Store;

#[derive(Clone, Debug, PartialEq)]
enum Part {
    Literal(String),
    Binding(Path),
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
                    let mut path = String::new();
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
                        path.push(inner);
                    }
                    assert!(closed, "template {text:?} has an unclosed binding");
                    parts.push(Part::Binding(Path::parse(&path)));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::Value;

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
