use regex::RegexBuilder;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchQuery {
    pattern: String,
    case_sensitive: bool,
    whole_word: bool,
    regex: bool,
}

impl SearchQuery {
    pub fn literal(pattern: impl Into<String>) -> Self {
        let pattern = pattern.into();
        assert!(
            !pattern.is_empty(),
            "a search query names a non-empty pattern"
        );
        Self {
            pattern,
            case_sensitive: false,
            whole_word: false,
            regex: false,
        }
    }

    pub fn regex(pattern: impl Into<String>) -> Self {
        let pattern = pattern.into();
        assert!(
            !pattern.is_empty(),
            "a search query names a non-empty pattern"
        );
        let query = Self {
            pattern,
            case_sensitive: false,
            whole_word: false,
            regex: true,
        };
        query.compile();
        query
    }

    pub fn with_case_sensitive(mut self, case_sensitive: bool) -> Self {
        self.case_sensitive = case_sensitive;
        self
    }

    pub fn with_whole_word(mut self, whole_word: bool) -> Self {
        self.whole_word = whole_word;
        self
    }

    pub fn pattern(&self) -> &str {
        &self.pattern
    }

    pub fn is_case_sensitive(&self) -> bool {
        self.case_sensitive
    }

    pub fn is_whole_word(&self) -> bool {
        self.whole_word
    }

    pub fn is_regex(&self) -> bool {
        self.regex
    }

    pub fn find(&self, text: &str) -> Vec<TextSearchMatch> {
        let regex = self.compile();
        regex
            .find_iter(text)
            .filter(|matched| matched.start() < matched.end())
            .map(|matched| TextSearchMatch::new(matched.start(), matched.end()))
            .collect()
    }

    fn compile(&self) -> regex::Regex {
        let body = if self.regex {
            self.pattern.clone()
        } else {
            regex::escape(&self.pattern)
        };
        let expression = if self.whole_word {
            format!(r"\b(?:{body})\b")
        } else {
            body
        };
        RegexBuilder::new(&expression)
            .case_insensitive(!self.case_sensitive)
            .multi_line(true)
            .build()
            .expect("a search query compiles to a regular expression")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextSearchMatch {
    start: usize,
    end: usize,
}

impl TextSearchMatch {
    pub fn new(start: usize, end: usize) -> Self {
        assert!(start < end, "a search match covers a non-empty range");
        Self { start, end }
    }

    pub fn start(self) -> usize {
        self.start
    }

    pub fn end(self) -> usize {
        self.end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_case_word_and_regex_queries_find_byte_ranges() {
        let text = "Teh teh theater\r\nteh";
        let literal = SearchQuery::literal("teh");
        assert_eq!(
            literal.find(text),
            vec![
                TextSearchMatch::new(0, 3),
                TextSearchMatch::new(4, 7),
                TextSearchMatch::new(17, 20),
            ]
        );
        let exact = SearchQuery::literal("Teh").with_case_sensitive(true);
        assert_eq!(exact.find(text), vec![TextSearchMatch::new(0, 3)]);
        let word = SearchQuery::literal("teh").with_whole_word(true);
        assert_eq!(
            word.find(text),
            vec![
                TextSearchMatch::new(0, 3),
                TextSearchMatch::new(4, 7),
                TextSearchMatch::new(17, 20),
            ]
        );
        let regex = SearchQuery::regex(r"t(eh|he)").with_whole_word(true);
        assert_eq!(
            regex.find(text),
            vec![
                TextSearchMatch::new(0, 3),
                TextSearchMatch::new(4, 7),
                TextSearchMatch::new(17, 20),
            ]
        );
        let anchors = SearchQuery::regex("^teh");
        assert_eq!(
            anchors.find(text),
            vec![TextSearchMatch::new(0, 3), TextSearchMatch::new(17, 20)]
        );
        let zero = SearchQuery::regex("x*").find("ab");
        assert!(zero.is_empty());
    }
}
