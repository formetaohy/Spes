#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpellingIssue {
    start: usize,
    end: usize,
    word: String,
    suggestions: Vec<String>,
}

impl SpellingIssue {
    pub fn new(
        start: usize,
        end: usize,
        word: impl Into<String>,
        suggestions: Vec<String>,
    ) -> Self {
        assert!(
            start < end,
            "a spelling issue covers a non-empty byte range"
        );
        let word = word.into();
        assert!(
            !word.is_empty(),
            "a spelling issue identifies its misspelled word"
        );
        Self {
            start,
            end,
            word,
            suggestions,
        }
    }

    pub fn start(&self) -> usize {
        self.start
    }

    pub fn end(&self) -> usize {
        self.end
    }

    pub fn word(&self) -> &str {
        &self.word
    }

    pub fn suggestions(&self) -> &[String] {
        &self.suggestions
    }
}
