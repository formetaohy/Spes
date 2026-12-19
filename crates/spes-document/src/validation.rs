use regex::Regex;
use spes_data::Value;

#[derive(Clone, Debug)]
pub struct Validation {
    required: bool,
    min_length: Option<usize>,
    max_length: Option<usize>,
    regex: Option<Regex>,
    message: Option<String>,
}

impl PartialEq for Validation {
    fn eq(&self, other: &Self) -> bool {
        self.required == other.required
            && self.min_length == other.min_length
            && self.max_length == other.max_length
            && self.regex.as_ref().map(Regex::as_str) == other.regex.as_ref().map(Regex::as_str)
            && self.message == other.message
    }
}

impl Validation {
    pub fn parse(value: &Value) -> Self {
        let table = value.as_table();
        for key in table.keys() {
            assert!(
                matches!(
                    key.as_str(),
                    "required" | "min_length" | "max_length" | "pattern" | "message"
                ),
                "unknown validation property {key:?}"
            );
        }
        let required = match table.get("required") {
            Some(value) => value.as_bool(),
            None => false,
        };
        let min_length = table
            .get("min_length")
            .map(|value| usize::try_from(value.as_int()).expect("min_length is non-negative"));
        let max_length = table
            .get("max_length")
            .map(|value| usize::try_from(value.as_int()).expect("max_length is non-negative"));
        if let (Some(min), Some(max)) = (min_length, max_length) {
            assert!(
                min <= max,
                "validation min_length does not exceed max_length"
            );
        }
        let regex = table.get("pattern").map(|value| {
            Regex::new(value.as_text()).expect("a validation pattern is a valid regex")
        });
        let message = table
            .get("message")
            .map(|value| value.as_text().to_string());
        assert!(
            required || min_length.is_some() || max_length.is_some() || regex.is_some(),
            "a validation declares at least one rule"
        );
        Self {
            required,
            min_length,
            max_length,
            regex,
            message,
        }
    }

    pub fn required(&self) -> bool {
        self.required
    }

    pub fn text_rules(&self) -> bool {
        self.min_length.is_some() || self.max_length.is_some() || self.regex.is_some()
    }

    pub fn validate_checked(&self, checked: bool) -> Option<String> {
        if self.required && !checked {
            return Some(
                self.message
                    .clone()
                    .unwrap_or_else(|| "selection is required".to_string()),
            );
        }
        None
    }

    pub fn validate(&self, text: &str) -> Option<String> {
        let fail = |detail: &str| Some(self.message.clone().unwrap_or_else(|| detail.to_string()));
        if self.required && text.is_empty() {
            return fail("value is required");
        }
        let length = text.chars().count();
        if let Some(min) = self.min_length
            && length < min
        {
            return fail("value is too short");
        }
        if let Some(max) = self.max_length
            && length > max
        {
            return fail("value is too long");
        }
        if let Some(regex) = &self.regex
            && !regex.is_match(text)
        {
            return fail("value does not match the required pattern");
        }
        None
    }
}
