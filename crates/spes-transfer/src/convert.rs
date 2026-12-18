mod html;
mod markdown;
mod rich;
mod rtf;

pub use html::parse_html as html_to_document;
pub use markdown::parse_markdown as markdown_to_document;
pub use rich::{
    RichBlock, RichCell, RichDocument, RichList, RichParagraph, RichRow, RichRun, RichStyle,
    RichTable, TextAlign, escape_html, escape_markdown,
};
pub use rtf::{parse as rtf_to_document, parse_bytes as rtf_from_bytes, render as document_to_rtf};

use rich::{
    push_run, push_style_html, style_background, style_color, style_font_family, style_font_size,
    style_is_bold, style_is_italic,
};
use spes_data::{RichText, RichTextSpan, Value};

pub fn document_to_html(document: &RichDocument) -> String {
    html::render_html(document)
}

pub fn document_to_markdown(document: &RichDocument) -> String {
    markdown::render_markdown(document)
}

pub fn document_to_plain(document: &RichDocument) -> String {
    document.plain_text()
}

fn style_runs(rich: &RichText) -> Vec<(String, RichStyle)> {
    let chars: Vec<char> = rich.text().chars().collect();
    let mut runs: Vec<(String, RichStyle)> = Vec::new();
    let mut cursor = 0usize;
    while cursor < chars.len() {
        let active = rich
            .spans()
            .iter()
            .find(|span| span.start <= cursor && cursor < span.end);
        let end = active.map_or_else(
            || {
                rich.spans()
                    .iter()
                    .filter(|span| span.start > cursor)
                    .map(|span| span.start)
                    .min()
                    .unwrap_or(chars.len())
            },
            |span| span.end,
        );
        let text: String = chars[cursor..end].iter().collect();
        let style = active.map_or_else(RichStyle::new, |span| span.style.clone());
        if let Some((last_text, last_style)) = runs.last_mut()
            && *last_style == style
        {
            last_text.push_str(&text);
        } else {
            runs.push((text, style));
        }
        cursor = end;
    }
    runs
}

pub fn rich_to_html(rich: &RichText) -> String {
    let mut out = String::new();
    for (text, style) in style_runs(rich) {
        if style.is_empty() {
            out.push_str(&escape_html(&text));
            continue;
        }
        out.push_str("<span");
        push_style_html(&style, &mut out, &[]);
        out.push('>');
        out.push_str(&escape_html(&text));
        out.push_str("</span>");
    }
    out
}

pub fn rich_to_markdown(rich: &RichText) -> String {
    let mut out = String::new();
    for (text, style) in style_runs(rich) {
        let escaped = escape_markdown(&text);
        let (underline, strike, _) = rich::style_decoration(&style);
        let mut segment = escaped;
        if underline {
            segment = format!("<u>{segment}</u>");
        }
        if strike {
            segment = format!("~~{segment}~~");
        }
        if style_is_bold(&style) && style_is_italic(&style) {
            segment = format!("***{segment}***");
        } else if style_is_bold(&style) {
            segment = format!("**{segment}**");
        } else if style_is_italic(&style) {
            segment = format!("*{segment}*");
        }
        let has_css = style_color(&style).is_some()
            || style_background(&style).is_some()
            || style_font_size(&style).is_some()
            || style_font_family(&style).is_some_and(|family| family != "monospace");
        if has_css {
            let mut css = RichStyle::new();
            for key in ["color", "background_color", "font_size", "font_family"] {
                if let Some(value) = style.get(key) {
                    css.insert(key.to_string(), value.clone());
                }
            }
            let mut tag = String::from("<span");
            push_style_html(&css, &mut tag, &[]);
            tag.push('>');
            segment = format!("{tag}{segment}</span>");
        }
        out.push_str(&segment);
    }
    out
}

pub fn rich_to_rtf(rich: &RichText) -> String {
    document_to_rtf(&rich_to_document(rich))
}

fn inline_style(style: &RichStyle) -> RichStyle {
    let mut filtered = RichStyle::new();
    for key in [
        "font_weight",
        "font_style",
        "font_size",
        "font_family",
        "color",
        "background_color",
        "text_decoration",
    ] {
        if let Some(value) = style.get(key) {
            filtered.insert(key.to_string(), value.clone());
        }
    }
    filtered
}

struct RichTextBuilder {
    text: String,
    chars: usize,
    spans: Vec<RichTextSpan>,
    pending_break: bool,
}

impl RichTextBuilder {
    fn new() -> Self {
        Self {
            text: String::new(),
            chars: 0,
            spans: Vec::new(),
            pending_break: false,
        }
    }

    fn break_line(&mut self) {
        if !self.text.is_empty() && !self.text.ends_with('\n') {
            self.pending_break = true;
        }
    }

    fn ensure_break(&mut self) {
        if self.pending_break {
            self.pending_break = false;
            self.push_raw("\n", &RichStyle::new());
        }
    }

    fn push_raw(&mut self, text: &str, style: &RichStyle) {
        if text.is_empty() {
            return;
        }
        let start = self.chars;
        self.text.push_str(text);
        self.chars += text.chars().count();
        let style = inline_style(style);
        if style.is_empty() {
            return;
        }
        if let Some(last) = self.spans.last_mut()
            && last.end == start
            && last.style == style
        {
            last.end = self.chars;
            return;
        }
        self.spans.push(RichTextSpan::new(start, self.chars, style));
    }

    fn push_runs(&mut self, runs: &[RichRun], extra: &RichStyle) {
        for run in runs {
            let mut style = extra.clone();
            for (key, value) in &run.style {
                style.insert(key.clone(), value.clone());
            }
            self.push_raw(&run.text, &style);
        }
    }

    fn finish(mut self) -> RichText {
        while self.text.ends_with('\n') {
            self.text.pop();
            self.chars -= 1;
        }
        self.spans.retain(|span| span.start < self.chars);
        for span in &mut self.spans {
            span.end = span.end.min(self.chars);
        }
        self.spans.retain(|span| span.start < span.end);
        RichText::new(self.text, self.spans)
    }
}

fn heading_style(level: u8) -> RichStyle {
    let mut style = RichStyle::new();
    style.insert("font_weight".to_string(), Value::Int(700));
    let size = match level {
        1 => 32.0,
        2 => 28.0,
        3 => 24.0,
        4 => 20.0,
        5 => 18.0,
        _ => 16.0,
    };
    style.insert("font_size".to_string(), Value::Float(size));
    style
}

fn flatten_blocks(blocks: &[RichBlock], out: &mut RichTextBuilder) {
    let mut first = true;
    for block in blocks {
        match block {
            RichBlock::Paragraph(paragraph) => {
                if !first {
                    out.break_line();
                }
                out.ensure_break();
                out.push_runs(&paragraph.runs, &RichStyle::new());
            }
            RichBlock::Heading { level, paragraph } => {
                if !first {
                    out.break_line();
                }
                out.ensure_break();
                out.push_runs(&paragraph.runs, &heading_style(*level));
            }
            RichBlock::List(list) => {
                for (index, item) in list.items.iter().enumerate() {
                    out.break_line();
                    out.ensure_break();
                    let marker = if list.ordered {
                        format!("{}. ", list.start + index as u64)
                    } else {
                        "- ".to_string()
                    };
                    out.push_raw(&marker, &RichStyle::new());
                    let mut item_first = true;
                    for block in item {
                        match block {
                            RichBlock::Paragraph(paragraph) if item_first => {
                                out.push_runs(&paragraph.runs, &RichStyle::new());
                                item_first = false;
                            }
                            other => {
                                out.break_line();
                                flatten_blocks(std::slice::from_ref(other), out);
                                item_first = false;
                            }
                        }
                    }
                }
            }
            RichBlock::Table(table) => {
                for row in &table.rows {
                    out.break_line();
                    out.ensure_break();
                    for (cell_index, cell) in row.cells.iter().enumerate() {
                        if cell_index > 0 {
                            out.push_raw("\t", &RichStyle::new());
                        }
                        let mut cell_builder = RichTextBuilder::new();
                        flatten_blocks(&cell.blocks, &mut cell_builder);
                        let cell = cell_builder.finish();
                        let cell_runs = style_runs(&cell);
                        for (text, style) in cell_runs {
                            out.push_raw(&text, &style);
                        }
                    }
                }
            }
            RichBlock::CodeBlock { text, .. } => {
                out.break_line();
                out.ensure_break();
                let mut style = RichStyle::new();
                style.insert(
                    "font_family".to_string(),
                    Value::Text("monospace".to_string()),
                );
                out.push_raw(text, &style);
            }
            RichBlock::BlockQuote(blocks) => {
                out.break_line();
                out.ensure_break();
                flatten_blocks(blocks, out);
            }
        }
        first = false;
    }
}

pub fn document_to_rich_text(document: &RichDocument) -> RichText {
    let mut builder = RichTextBuilder::new();
    flatten_blocks(&document.blocks, &mut builder);
    builder.finish()
}

pub fn rich_to_document(rich: &RichText) -> RichDocument {
    let mut blocks = Vec::new();
    let chars: Vec<char> = rich.text().chars().collect();
    let mut start = 0usize;
    for (index, character) in chars.iter().enumerate() {
        if *character == '\n' {
            blocks.push(RichBlock::Paragraph(paragraph_from_range(
                rich, start, index,
            )));
            start = index + 1;
        }
    }
    if start <= chars.len() && (start < chars.len() || blocks.is_empty()) {
        blocks.push(RichBlock::Paragraph(paragraph_from_range(
            rich,
            start,
            chars.len(),
        )));
    }
    RichDocument::new(blocks)
}

fn paragraph_from_range(rich: &RichText, start: usize, end: usize) -> RichParagraph {
    let chars: Vec<char> = rich.text().chars().collect();
    let mut runs = Vec::new();
    let mut cursor = start;
    while cursor < end {
        let active = rich
            .spans()
            .iter()
            .find(|span| span.start <= cursor && cursor < span.end);
        let run_end = active.map_or_else(
            || {
                rich.spans()
                    .iter()
                    .filter(|span| span.start > cursor)
                    .map(|span| span.start)
                    .min()
                    .unwrap_or(end)
                    .min(end)
            },
            |span| span.end.min(end),
        );
        let text: String = chars[cursor..run_end].iter().collect();
        let style = active.map_or_else(RichStyle::new, |span| span.style.clone());
        push_run(&mut runs, &text, &style);
        cursor = run_end;
    }
    RichParagraph::new(runs)
}

pub fn html_to_rich(html: &str) -> RichText {
    document_to_rich_text(&html_to_document(html))
}

pub fn html_to_plain(html: &str) -> String {
    document_to_plain(&html_to_document(html))
}

pub fn markdown_to_html(markdown: &str) -> String {
    document_to_html(&markdown_to_document(markdown))
}

pub fn markdown_to_plain(markdown: &str) -> String {
    document_to_plain(&markdown_to_document(markdown))
}

pub fn markdown_to_rich(markdown: &str) -> RichText {
    document_to_rich_text(&markdown_to_document(markdown))
}

pub fn html_to_markdown(html: &str) -> String {
    document_to_markdown(&html_to_document(html))
}

pub fn rtf_to_rich(rtf: &str) -> RichText {
    document_to_rich_text(&rtf_to_document(rtf))
}

pub fn rtf_to_plain(rtf: &str) -> String {
    document_to_plain(&rtf_to_document(rtf))
}

pub fn rtf_to_html(rtf: &str) -> String {
    document_to_html(&rtf_to_document(rtf))
}

pub fn rtf_to_markdown(rtf: &str) -> String {
    document_to_markdown(&rtf_to_document(rtf))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TransferData;
    use spes_data::Value;

    fn styled(text: &str, pairs: &[(&str, Value)]) -> RichRun {
        let mut style = RichStyle::new();
        for (key, value) in pairs {
            style.insert(key.to_string(), value.clone());
        }
        RichRun::new(text, style)
    }

    fn paragraph(align: Option<TextAlign>, runs: Vec<RichRun>) -> RichBlock {
        RichBlock::Paragraph(RichParagraph { align, runs })
    }

    fn cell(text: &str, header: bool, align: Option<TextAlign>) -> RichCell {
        RichCell {
            blocks: vec![paragraph(None, vec![RichRun::plain(text)])],
            align,
            header,
        }
    }

    fn sample_document() -> RichDocument {
        RichDocument::new(vec![
            RichBlock::Heading {
                level: 2,
                paragraph: RichParagraph {
                    align: None,
                    runs: vec![RichRun::plain("标题 😀")],
                },
            },
            paragraph(
                Some(TextAlign::Center),
                vec![
                    styled(
                        "Bold ",
                        &[
                            ("font_weight", Value::Int(700)),
                            ("font_style", Value::Text("italic".into())),
                        ],
                    ),
                    styled(
                        "docs",
                        &[("link", Value::Text("https://example.com/a?b=1&c=2".into()))],
                    ),
                    styled(
                        " colored",
                        &[
                            ("color", Value::Text("#ff0000".into())),
                            ("background_color", Value::Text("#00ff00".into())),
                            ("font_size", Value::Float(18.0)),
                            ("font_family", Value::Text("Georgia".into())),
                            (
                                "text_decoration",
                                Value::Text("underline strikethrough".into()),
                            ),
                        ],
                    ),
                ],
            ),
            RichBlock::List(RichList {
                ordered: true,
                start: 3,
                items: vec![
                    vec![paragraph(None, vec![RichRun::plain("First")])],
                    vec![paragraph(None, vec![RichRun::plain("Second")])],
                    vec![
                        paragraph(None, vec![RichRun::plain("Third")]),
                        RichBlock::List(RichList {
                            ordered: false,
                            start: 1,
                            items: vec![
                                vec![paragraph(None, vec![RichRun::plain("Nested")])],
                                vec![paragraph(None, vec![RichRun::plain("Leaf 🍃")])],
                            ],
                        }),
                    ],
                ],
            }),
            RichBlock::Table(RichTable {
                alignments: vec![Some(TextAlign::Center), Some(TextAlign::Right)],
                rows: vec![
                    RichRow {
                        cells: vec![
                            cell("Name", true, Some(TextAlign::Center)),
                            cell("Score", true, Some(TextAlign::Right)),
                        ],
                    },
                    RichRow {
                        cells: vec![
                            cell("Alice 中文", false, Some(TextAlign::Center)),
                            cell("10", false, Some(TextAlign::Right)),
                        ],
                    },
                ],
            }),
            RichBlock::BlockQuote(vec![paragraph(None, vec![RichRun::plain("Quoted — text")])]),
        ])
    }

    #[test]
    fn rich_document_round_trips_through_html() {
        let document = sample_document();
        let html = document_to_html(&document);
        assert!(html.contains("<h2>标题 😀</h2>"), "{html}");
        assert!(html.contains("text-align:center"), "{html}");
        assert!(html.contains("https://example.com/a?b=1&amp;c=2"), "{html}");
        assert!(html.contains("<ol start=\"3\"><li>First</li>"), "{html}");
        assert!(html.contains("<ul><li>Nested</li>"), "{html}");
        assert!(html.contains("<th"), "{html}");
        assert!(html.contains("<blockquote>"), "{html}");
        let parsed = html_to_document(&html);
        assert_eq!(parsed, document);
    }

    #[test]
    fn rich_document_round_trips_through_markdown() {
        let document = RichDocument::new(vec![
            RichBlock::Heading {
                level: 1,
                paragraph: RichParagraph::new(vec![RichRun::plain("Title")]),
            },
            paragraph(
                None,
                vec![
                    styled("bold", &[("font_weight", Value::Int(700))]),
                    RichRun::plain(" and "),
                    styled("soft", &[("font_style", Value::Text("italic".into()))]),
                    RichRun::plain(" with "),
                    styled("code", &[("font_family", Value::Text("monospace".into()))]),
                    RichRun::plain(" and "),
                    styled(
                        "link",
                        &[("link", Value::Text("https://example.com".into()))],
                    ),
                ],
            ),
            RichBlock::List(RichList {
                ordered: false,
                start: 1,
                items: vec![
                    vec![paragraph(None, vec![RichRun::plain("one")])],
                    vec![
                        paragraph(None, vec![RichRun::plain("two")]),
                        RichBlock::List(RichList {
                            ordered: true,
                            start: 1,
                            items: vec![vec![paragraph(None, vec![RichRun::plain("nested")])]],
                        }),
                    ],
                ],
            }),
            RichBlock::Table(RichTable {
                alignments: vec![Some(TextAlign::Left), Some(TextAlign::Right)],
                rows: vec![
                    RichRow {
                        cells: vec![cell("Name", true, None), cell("Score", true, None)],
                    },
                    RichRow {
                        cells: vec![cell("Alice", false, None), cell("10", false, None)],
                    },
                ],
            }),
            RichBlock::BlockQuote(vec![paragraph(None, vec![RichRun::plain("quoted 文本")])]),
            RichBlock::CodeBlock {
                language: Some("rust".into()),
                text: "fn main() {}".into(),
            },
        ]);
        let markdown = document_to_markdown(&document);
        assert!(markdown.contains("# Title"), "{markdown}");
        assert!(markdown.contains("**bold**"), "{markdown}");
        assert!(
            markdown.contains("[link](https://example.com)"),
            "{markdown}"
        );
        assert!(markdown.contains("- one"), "{markdown}");
        assert!(markdown.contains("1. nested"), "{markdown}");
        assert!(markdown.contains("| Name | Score |"), "{markdown}");
        assert!(markdown.contains("> quoted 文本"), "{markdown}");
        let parsed = markdown_to_document(&markdown);
        assert_eq!(parsed, document);
    }

    #[test]
    fn rich_document_round_trips_through_rtf() {
        let document = sample_document();
        let rtf = document_to_rtf(&document);
        assert!(rtf.starts_with("{\\rtf1"), "{rtf}");
        let parsed = rtf_to_document(&rtf);
        assert_eq!(parsed, document);
    }

    #[test]
    fn rich_document_cross_format_conversions_preserve_structure() {
        let document = sample_document();
        let html = document_to_html(&document);
        let from_html = rtf_to_document(&document_to_rtf(&html_to_document(&html)));
        assert_eq!(from_html, document);
        let markdown = document_to_markdown(&markdown_to_document(&html_to_markdown(&html)));
        assert!(markdown.contains("| Name | Score |"), "{markdown}");
        let data = TransferData::from_document(&document);
        let roundtrip = rtf_to_document(&data.rtf().expect("document RTF exists"));
        assert_eq!(roundtrip, document);
        assert_eq!(data.document().expect("document view exists"), document);
    }
}
