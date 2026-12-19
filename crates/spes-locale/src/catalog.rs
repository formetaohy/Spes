use crate::Locale;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Catalog {
    default_locale: Locale,
    messages: BTreeMap<Locale, BTreeMap<String, String>>,
}

impl Default for Catalog {
    fn default() -> Self {
        Self::new(Locale::en_us())
    }
}

impl Catalog {
    pub fn new(default_locale: Locale) -> Self {
        Self {
            default_locale,
            messages: BTreeMap::new(),
        }
    }

    pub fn default_locale(&self) -> &Locale {
        &self.default_locale
    }

    pub fn set_default_locale(&mut self, locale: Locale) {
        self.default_locale = locale;
    }

    pub fn insert_message(
        &mut self,
        locale: Locale,
        key: impl Into<String>,
        pattern: impl Into<String>,
    ) {
        let key = key.into();
        validate_message_id(&key);
        let pattern = pattern.into();
        self.messages
            .entry(locale)
            .or_default()
            .insert(key, pattern);
    }

    pub fn message(&self, locale: &Locale, key: &str) -> Option<&str> {
        self.messages
            .get(locale)
            .and_then(|messages| messages.get(key))
            .map(String::as_str)
    }

    pub fn locales(&self) -> impl Iterator<Item = &Locale> {
        self.messages.keys()
    }

    pub(crate) fn messages(&self, locale: &Locale) -> Option<&BTreeMap<String, String>> {
        self.messages.get(locale)
    }
}

pub fn validate_message_id(key: &str) {
    let mut characters = key.chars();
    let first = characters
        .next()
        .unwrap_or_else(|| panic!("a message identifier is non-empty"));
    assert!(
        first.is_ascii_alphabetic(),
        "the message identifier {key:?} starts with an ASCII letter"
    );
    assert!(
        characters
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-')),
        "the message identifier {key:?} contains only ASCII letters, digits, underscores and hyphens"
    );
}

pub fn validate_argument_name(name: &str) {
    let mut characters = name.chars();
    let first = characters
        .next()
        .unwrap_or_else(|| panic!("a message argument name is non-empty"));
    assert!(
        first.is_ascii_alphabetic() || first == '_',
        "the message argument {name:?} starts with an ASCII letter or underscore"
    );
    assert!(
        characters.all(|character| character.is_ascii_alphanumeric() || character == '_'),
        "the message argument {name:?} contains only ASCII letters, digits and underscores"
    );
}
