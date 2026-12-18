use crate::value::Value;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct RichTextSpan {
    pub start: usize,
    pub end: usize,
    pub style: BTreeMap<String, Value>,
}

impl RichTextSpan {
    pub fn new(start: usize, end: usize, style: BTreeMap<String, Value>) -> Self {
        Self { start, end, style }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RichText {
    text: String,
    spans: Vec<RichTextSpan>,
}

impl RichText {
    pub fn new(text: impl Into<String>, spans: Vec<RichTextSpan>) -> Self {
        let text = text.into();
        let char_len = text.chars().count();
        let spans = normalize_spans(char_len, spans);
        Self { text, spans }
    }

    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            spans: Vec::new(),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn spans(&self) -> &[RichTextSpan] {
        &self.spans
    }

    pub fn char_len(&self) -> usize {
        self.text.chars().count()
    }

    pub fn with_text(&self, text: &str) -> Self {
        let old_chars: Vec<char> = self.text.chars().collect();
        let new_chars: Vec<char> = text.chars().collect();
        let old_len = old_chars.len();
        let new_len = new_chars.len();
        let mut prefix = 0;
        let limit = old_len.min(new_len);
        while prefix < limit && old_chars[prefix] == new_chars[prefix] {
            prefix += 1;
        }
        let mut suffix = 0;
        while suffix < old_len - prefix
            && suffix < new_len - prefix
            && old_chars[old_len - 1 - suffix] == new_chars[new_len - 1 - suffix]
        {
            suffix += 1;
        }
        let suffix_start = old_len - suffix;
        let delta = new_len as isize - old_len as isize;
        let mut mapped = Vec::new();
        for span in &self.spans {
            let start = span.start.min(prefix);
            let end = span.end.min(prefix);
            if start < end {
                mapped.push(RichTextSpan::new(start, end, span.style.clone()));
            }
            let start = span.start.max(suffix_start).min(old_len);
            let end = span.end.max(suffix_start).min(old_len);
            if start < end {
                let start = (start as isize + delta) as usize;
                let end = (end as isize + delta) as usize;
                mapped.push(RichTextSpan::new(start, end, span.style.clone()));
            }
        }
        let inserted_end = new_len - suffix;
        if prefix < inserted_end && old_len > 0 {
            let probe = prefix.min(old_len - 1);
            if let Some(span) = self
                .spans
                .iter()
                .find(|span| span.start <= probe && probe < span.end)
            {
                mapped.push(RichTextSpan::new(prefix, inserted_end, span.style.clone()));
            }
        }
        Self::new(text, mapped)
    }

    pub fn merge_spans(&mut self, spans: &[RichTextSpan]) -> bool {
        let char_len = self.char_len();
        for span in spans {
            assert!(
                span.start <= span.end && span.end <= char_len,
                "a rich text span range lies within the text characters"
            );
        }
        let mut combined = self.spans.clone();
        combined.extend(spans.iter().cloned());
        let next = normalize_spans(char_len, combined);
        if next == self.spans {
            false
        } else {
            self.spans = next;
            true
        }
    }

    pub fn merged_with(&self, incoming: &RichText) -> Self {
        let mut merged = self.with_text(incoming.text());
        merged.merge_spans(incoming.spans());
        merged
    }
}

fn normalize_spans(char_len: usize, spans: Vec<RichTextSpan>) -> Vec<RichTextSpan> {
    let mut boundaries = Vec::with_capacity(spans.len() * 2 + 2);
    boundaries.push(0);
    boundaries.push(char_len);
    for span in &spans {
        assert!(
            span.start <= span.end && span.end <= char_len,
            "a rich text span range lies within the text characters"
        );
        if span.start < span.end {
            boundaries.push(span.start);
            boundaries.push(span.end);
        }
    }
    boundaries.sort_unstable();
    boundaries.dedup();
    let mut normalized: Vec<RichTextSpan> = Vec::new();
    for pair in boundaries.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        if start == end {
            continue;
        }
        let mut style = BTreeMap::new();
        for span in &spans {
            if span.start <= start && end <= span.end {
                for (key, value) in &span.style {
                    style.insert(key.clone(), value.clone());
                }
            }
        }
        if style.is_empty() {
            continue;
        }
        if let Some(last) = normalized.last_mut()
            && last.end == start
            && last.style == style
        {
            last.end = end;
            continue;
        }
        normalized.push(RichTextSpan::new(start, end, style));
    }
    normalized
}

#[cfg(test)]
mod tests {
    use super::*;

    fn red() -> BTreeMap<String, Value> {
        BTreeMap::from([("color".to_string(), Value::Text("#ff0000".into()))])
    }

    fn bold() -> BTreeMap<String, Value> {
        BTreeMap::from([("font_weight".to_string(), Value::Int(700))])
    }

    #[test]
    fn normalizes_overlapping_ranges_and_merges_properties() {
        let mut rich = RichText::new(
            "Hello world",
            vec![
                RichTextSpan::new(0, 11, red()),
                RichTextSpan::new(0, 5, bold()),
            ],
        );
        assert_eq!(rich.spans().len(), 2);
        assert_eq!(rich.spans()[0].start, 0);
        assert_eq!(rich.spans()[0].end, 5);
        assert_eq!(
            rich.spans()[0].style.get("color"),
            Some(&Value::Text("#ff0000".into()))
        );
        assert_eq!(
            rich.spans()[0].style.get("font_weight"),
            Some(&Value::Int(700))
        );
        assert_eq!(rich.spans()[1].start, 5);
        assert_eq!(rich.spans()[1].end, 11);
        assert!(rich.merge_spans(&[RichTextSpan::new(6, 11, bold())]));
        assert_eq!(rich.spans().len(), 3);
        assert_eq!(rich.spans()[2].start, 6);
        assert_eq!(rich.spans()[2].end, 11);
        assert_eq!(
            rich.spans()[2].style.get("font_weight"),
            Some(&Value::Int(700))
        );
    }

    #[test]
    fn external_text_update_preserves_styles_by_character_range() {
        let rich = RichText::new("Hello world", vec![RichTextSpan::new(0, 5, red())]);
        let updated = rich.with_text("Hello brave world");
        assert_eq!(updated.text(), "Hello brave world");
        assert_eq!(updated.spans().len(), 1);
        assert_eq!(updated.spans()[0].start, 0);
        assert_eq!(updated.spans()[0].end, 5);
        let replaced = rich.with_text("Hello there");
        assert_eq!(replaced.spans().len(), 1);
        assert_eq!(replaced.spans()[0].start, 0);
        assert_eq!(replaced.spans()[0].end, 5);
        let inserted_inside = rich.with_text("HeXllo world");
        let spans = inserted_inside.spans();
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].start, 0);
        assert_eq!(spans[0].end, 6);
        let shifted = rich.with_text("Say Hello world");
        assert_eq!(shifted.spans().len(), 1);
        assert_eq!(shifted.spans()[0].start, 0);
        assert_eq!(shifted.spans()[0].end, 9);
    }
}
