use super::html::{parse_html, render_runs_html};
use super::rich::{
    RichBlock, RichCell, RichDocument, RichList, RichParagraph, RichRow, RichRun, RichStyle,
    RichTable, TextAlign, escape_html, escape_markdown, merge_style, push_run, push_style_html,
    style_decoration, style_font_family, style_is_bold, style_is_italic, style_is_monospace,
    style_link, style_weight,
};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use spes_data::Value;
use std::collections::BTreeMap;

fn markdown_options() -> Options {
    Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_TABLES
        | Options::ENABLE_GFM
}

enum Context {
    Root(Vec<RichBlock>),
    Quote(Vec<RichBlock>),
    List {
        list: RichList,
    },
    Item {
        blocks: Vec<RichBlock>,
        runs: Vec<RichRun>,
    },
    Paragraph {
        align: Option<TextAlign>,
        runs: Vec<RichRun>,
    },
    Heading {
        level: u8,
        runs: Vec<RichRun>,
    },
    CodeBlock {
        language: Option<String>,
        text: String,
    },
    Table {
        table: RichTable,
    },
    TableHead {
        cells: Vec<RichCell>,
    },
    TableRow {
        cells: Vec<RichCell>,
        header: bool,
    },
    TableCell {
        runs: Vec<RichRun>,
        header: bool,
    },
    HtmlBlock {
        html: String,
    },
}

struct ParserState {
    stack: Vec<Context>,
    style_stack: Vec<RichStyle>,
    html_stack: Vec<(String, RichStyle)>,
    image_depth: usize,
}

impl ParserState {
    fn new() -> Self {
        Self {
            stack: vec![Context::Root(Vec::new())],
            style_stack: Vec::new(),
            html_stack: Vec::new(),
            image_depth: 0,
        }
    }

    fn inline_style(&self) -> RichStyle {
        let mut layers: Vec<RichStyle> = self.style_stack.clone();
        for (_, layer) in &self.html_stack {
            layers.push(layer.clone());
        }
        merge_style(&layers)
    }

    fn push_inline(&mut self, text: &str, style: &RichStyle) {
        let Some(context) = self.stack.last_mut() else {
            return;
        };
        match context {
            Context::Paragraph { runs, .. }
            | Context::Heading { runs, .. }
            | Context::TableCell { runs, .. }
            | Context::Item { runs, .. } => push_run(runs, text, style),
            _ => {}
        }
    }

    fn flush_item_runs(item: &mut Context) {
        let Context::Item { blocks, runs } = item else {
            return;
        };
        if !runs.is_empty() {
            let runs = std::mem::take(runs);
            blocks.push(RichBlock::Paragraph(RichParagraph::new(runs)));
        }
    }

    fn push_block(&mut self, block: RichBlock) {
        if matches!(self.stack.last(), Some(Context::Item { .. })) {
            let item = self.stack.last_mut().expect("the item context exists");
            Self::flush_item_runs(item);
        }
        match self.stack.last_mut() {
            Some(Context::Root(blocks) | Context::Quote(blocks)) => blocks.push(block),
            Some(Context::Item { blocks, .. }) => blocks.push(block),
            Some(Context::List { list, .. }) => {
                if let Some(item) = list.items.last_mut() {
                    item.push(block);
                }
            }
            _ => panic!("a markdown block is placed in a block container"),
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Paragraph => self.stack.push(Context::Paragraph {
                align: None,
                runs: Vec::new(),
            }),
            Tag::Heading { level, .. } => {
                let level = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                };
                self.stack.push(Context::Heading {
                    level,
                    runs: Vec::new(),
                });
            }
            Tag::BlockQuote(_) => self.stack.push(Context::Quote(Vec::new())),
            Tag::CodeBlock(kind) => {
                let language = match kind {
                    CodeBlockKind::Fenced(info) => info
                        .split_whitespace()
                        .next()
                        .filter(|word| !word.is_empty())
                        .map(str::to_string),
                    CodeBlockKind::Indented => None,
                };
                self.stack.push(Context::CodeBlock {
                    language,
                    text: String::new(),
                });
            }
            Tag::List(start) => {
                let ordered = start.is_some();
                self.stack.push(Context::List {
                    list: RichList {
                        ordered,
                        start: start.unwrap_or(1),
                        items: Vec::new(),
                    },
                });
            }
            Tag::Item => self.stack.push(Context::Item {
                blocks: Vec::new(),
                runs: Vec::new(),
            }),
            Tag::Emphasis => self.style_stack.push(BTreeMap::from([(
                "font_style".to_string(),
                Value::Text("italic".to_string()),
            )])),
            Tag::Strong => self.style_stack.push(BTreeMap::from([(
                "font_weight".to_string(),
                Value::Int(700),
            )])),
            Tag::Strikethrough => self.style_stack.push(BTreeMap::from([(
                "text_decoration".to_string(),
                Value::Text("strikethrough".to_string()),
            )])),
            Tag::Link { dest_url, .. } => self.style_stack.push(BTreeMap::from([(
                "link".to_string(),
                Value::Text(dest_url.to_string()),
            )])),
            Tag::Image { .. } => self.image_depth += 1,
            Tag::Table(alignments) => {
                let alignments = alignments
                    .into_iter()
                    .map(|alignment| match alignment {
                        Alignment::None => None,
                        Alignment::Left => Some(TextAlign::Left),
                        Alignment::Center => Some(TextAlign::Center),
                        Alignment::Right => Some(TextAlign::Right),
                    })
                    .collect();
                self.stack.push(Context::Table {
                    table: RichTable {
                        alignments,
                        rows: Vec::new(),
                    },
                });
            }
            Tag::TableHead => self.stack.push(Context::TableHead { cells: Vec::new() }),
            Tag::TableRow => self.stack.push(Context::TableRow {
                cells: Vec::new(),
                header: false,
            }),
            Tag::TableCell => {
                let header = match self.stack.last() {
                    Some(Context::TableRow { header, .. }) => *header,
                    Some(Context::TableHead { .. }) => true,
                    _ => panic!("a markdown table cell belongs to a row"),
                };
                self.stack.push(Context::TableCell {
                    runs: Vec::new(),
                    header,
                });
            }
            Tag::HtmlBlock => self.stack.push(Context::HtmlBlock {
                html: String::new(),
            }),
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => {
                let Some(Context::Paragraph { align, runs }) = self.stack.pop() else {
                    panic!("a markdown paragraph closes its own context");
                };
                if !runs.is_empty() {
                    self.push_block(RichBlock::Paragraph(RichParagraph { align, runs }));
                }
            }
            TagEnd::Heading(_) => {
                let Some(Context::Heading { level, runs }) = self.stack.pop() else {
                    panic!("a markdown heading closes its own context");
                };
                self.push_block(RichBlock::Heading {
                    level,
                    paragraph: RichParagraph::new(runs),
                });
            }
            TagEnd::BlockQuote(_) => {
                let Some(Context::Quote(blocks)) = self.stack.pop() else {
                    panic!("a markdown blockquote closes its own context");
                };
                if !blocks.is_empty() {
                    self.push_block(RichBlock::BlockQuote(blocks));
                }
            }
            TagEnd::CodeBlock => {
                let Some(Context::CodeBlock { language, text }) = self.stack.pop() else {
                    panic!("a markdown code block closes its own context");
                };
                let text = text.strip_suffix('\n').unwrap_or(&text).to_string();
                self.push_block(RichBlock::CodeBlock { language, text });
            }
            TagEnd::List(_) => {
                let Some(Context::List { list, .. }) = self.stack.pop() else {
                    panic!("a markdown list closes its own context");
                };
                if !list.items.is_empty() {
                    self.push_block(RichBlock::List(list));
                }
            }
            TagEnd::Item => {
                let Some(mut item) = self.stack.pop() else {
                    panic!("a markdown list item closes its own context");
                };
                if !matches!(item, Context::Item { .. }) {
                    panic!("a markdown list item closes its own context");
                }
                Self::flush_item_runs(&mut item);
                let Context::Item { blocks, .. } = item else {
                    unreachable!("the item context was checked");
                };
                let Some(Context::List { list }) = self.stack.last_mut() else {
                    panic!("a markdown list item belongs to a list");
                };
                list.items.push(blocks);
            }
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link => {
                self.style_stack.pop();
            }
            TagEnd::Image => self.image_depth = self.image_depth.saturating_sub(1),
            TagEnd::Table => {
                let Some(Context::Table { table }) = self.stack.pop() else {
                    panic!("a markdown table closes its own context");
                };
                if !table.rows.is_empty() {
                    self.push_block(RichBlock::Table(table));
                }
            }
            TagEnd::TableHead => {
                let Some(Context::TableHead { cells }) = self.stack.pop() else {
                    panic!("a markdown table head closes its own context");
                };
                let Some(Context::Table { table }) = self.stack.last_mut() else {
                    panic!("a markdown table head belongs to a table");
                };
                table.rows.push(RichRow { cells });
            }
            TagEnd::TableRow => {
                let Some(Context::TableRow { cells, .. }) = self.stack.pop() else {
                    panic!("a markdown table row closes its own context");
                };
                let Some(Context::Table { table }) = self.stack.last_mut() else {
                    panic!("a markdown table row belongs to a table");
                };
                table.rows.push(RichRow { cells });
            }
            TagEnd::TableCell => {
                let Some(Context::TableCell { runs, header }) = self.stack.pop() else {
                    panic!("a markdown table cell closes its own context");
                };
                let cell = RichCell {
                    blocks: vec![RichBlock::Paragraph(RichParagraph::new(runs))],
                    align: None,
                    header,
                };
                match self.stack.last_mut() {
                    Some(Context::TableRow { cells, .. }) | Some(Context::TableHead { cells }) => {
                        cells.push(cell)
                    }
                    _ => panic!("a markdown table cell belongs to a row"),
                }
            }
            TagEnd::HtmlBlock => {
                let Some(Context::HtmlBlock { html }) = self.stack.pop() else {
                    panic!("a markdown HTML block closes its own context");
                };
                let parsed = parse_html(&html);
                for block in parsed.blocks {
                    self.push_block(block);
                }
            }
            _ => {}
        }
    }

    fn finish(mut self) -> RichDocument {
        let Some(Context::Root(blocks)) = self.stack.pop() else {
            panic!("the markdown parser ends at its root");
        };
        RichDocument::new(blocks)
    }
}

fn inline_html_tag(tag: &str) -> Option<(bool, String, RichStyle)> {
    let trimmed = tag.trim();
    if trimmed.starts_with("<!--") || trimmed.starts_with("<?") || trimmed.starts_with("<!") {
        return None;
    }
    let closing = trimmed.starts_with("</");
    let inner = trimmed
        .trim_start_matches('<')
        .trim_start_matches('/')
        .trim_end_matches('>')
        .trim_end_matches('/')
        .trim();
    let name = inner
        .split(|character: char| character.is_whitespace() || character == '/')
        .next()?
        .to_ascii_lowercase();
    if name.is_empty() {
        return None;
    }
    if closing {
        return Some((true, name, RichStyle::new()));
    }
    let style = super::html::style_from_inline_tag(trimmed)?;
    Some((false, name, style))
}

pub fn parse_markdown(markdown: &str) -> RichDocument {
    let parser = Parser::new_ext(markdown, markdown_options());
    let mut state = ParserState::new();
    for event in parser {
        match event {
            Event::Start(tag) => state.start(tag),
            Event::End(tag) => state.end(tag),
            Event::Text(text) => {
                if let Some(Context::CodeBlock { text: buffer, .. }) = state.stack.last_mut() {
                    buffer.push_str(&text);
                    continue;
                }
                if state.image_depth == 0 {
                    let style = state.inline_style();
                    state.push_inline(&text, &style);
                }
            }
            Event::Code(text) => {
                if state.image_depth == 0 {
                    let mut style = state.inline_style();
                    style.insert(
                        "font_family".to_string(),
                        Value::Text("monospace".to_string()),
                    );
                    state.push_inline(&text, &style);
                }
            }
            Event::SoftBreak => {
                if state.image_depth == 0 {
                    let style = state.inline_style();
                    state.push_inline(" ", &style);
                }
            }
            Event::HardBreak => {
                if state.image_depth == 0 {
                    let style = state.inline_style();
                    state.push_inline("\n", &style);
                }
            }
            Event::Html(text) => {
                if let Some(Context::HtmlBlock { html }) = state.stack.last_mut() {
                    html.push_str(&text);
                }
            }
            Event::InlineHtml(tag) => {
                if let Some((closing, name, style)) = inline_html_tag(&tag) {
                    if closing {
                        if let Some(index) =
                            state.html_stack.iter().rposition(|(open, _)| *open == name)
                        {
                            state.html_stack.remove(index);
                        }
                    } else if name == "br" {
                        let style = state.inline_style();
                        state.push_inline("\n", &style);
                    } else if !matches!(name.as_str(), "img" | "input" | "hr" | "wbr") {
                        state.html_stack.push((name, style));
                    }
                }
            }
            Event::Rule => {}
            _ => {}
        }
    }
    state.finish()
}

fn align_marker(align: Option<TextAlign>) -> &'static str {
    match align {
        None | Some(TextAlign::Left) => ":---",
        Some(TextAlign::Center) => ":---:",
        Some(TextAlign::Right) => "---:",
        Some(TextAlign::Justify) => ":---",
    }
}

fn markdown_css(style: &RichStyle) -> RichStyle {
    let mut css = RichStyle::new();
    if let Some(weight) = style_weight(style)
        && weight < 600
    {
        css.insert("font_weight".to_string(), Value::Int(weight));
    }
    for key in ["color", "background_color", "font_size"] {
        if let Some(value) = style.get(key) {
            css.insert(key.to_string(), value.clone());
        }
    }
    if !style_is_monospace(style)
        && let Some(family) = style_font_family(style)
    {
        css.insert("font_family".to_string(), Value::Text(family.to_string()));
    }
    css
}

fn render_run_markdown(run: &RichRun, table_cell: bool) -> String {
    let style = &run.style;
    let mut text = if style_is_monospace(style) {
        let escaped = escape_html(&run.text);
        format!("<code>{}</code>", escaped.replace('\n', "<br>"))
    } else {
        let mut parts = Vec::new();
        for (index, line) in run.text.split('\n').enumerate() {
            if index > 0 {
                parts.push("<br>".to_string());
            }
            let mut escaped = escape_markdown(line);
            if table_cell {
                escaped = escaped.replace('|', "\\|");
            }
            parts.push(escaped);
        }
        parts.join("")
    };
    let (underline, strike, overline) = style_decoration(style);
    if underline || overline {
        text = format!("<u>{text}</u>");
    }
    if strike {
        text = format!("~~{text}~~");
    }
    if style_is_bold(style) && style_is_italic(style) {
        text = format!("***{text}***");
    } else if style_is_bold(style) {
        text = format!("**{text}**");
    } else if style_is_italic(style) {
        text = format!("*{text}*");
    }
    if let Some(link) = style_link(style) {
        text = format!("[{text}]({link})");
    }
    let css = markdown_css(style);
    if !css.is_empty() {
        let mut open = String::from("<span");
        push_style_html(&css, &mut open, &[]);
        open.push('>');
        text = format!("{open}{text}</span>");
    }
    text
}

fn render_runs_markdown(runs: &[RichRun], table_cell: bool) -> String {
    let mut out = String::new();
    for run in runs {
        out.push_str(&render_run_markdown(run, table_cell));
    }
    out
}

fn render_aligned_html(paragraph: &RichParagraph, out: &mut String) {
    out.push_str("<p");
    if let Some(align) = paragraph.align
        && align != TextAlign::Left
    {
        out.push_str(&format!(" style=\"text-align:{}\"", align.name()));
    }
    out.push('>');
    render_runs_html(&paragraph.runs, out);
    out.push_str("</p>");
}

fn plain_cell_text(cell: &RichCell) -> String {
    let mut out = String::new();
    for block in &cell.blocks {
        let mut part = String::new();
        write_inline_markdown(block, &mut part);
        if !part.is_empty() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&part);
        }
    }
    out
}

fn write_inline_markdown(block: &RichBlock, out: &mut String) {
    match block {
        RichBlock::Paragraph(paragraph) => {
            out.push_str(&render_runs_markdown(&paragraph.runs, false));
        }
        RichBlock::Heading { paragraph, .. } => {
            out.push_str(&render_runs_markdown(&paragraph.runs, false));
        }
        RichBlock::List(list) => {
            for item in &list.items {
                let mut text = String::new();
                for block in item {
                    write_inline_markdown(block, &mut text);
                }
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(&text);
            }
        }
        RichBlock::Table(table) => {
            for row in &table.rows {
                for cell in &row.cells {
                    let text = plain_cell_text(cell);
                    if !out.is_empty() {
                        out.push(' ');
                    }
                    out.push_str(&text);
                }
            }
        }
        RichBlock::CodeBlock { text, .. } => out.push_str(&escape_html(text)),
        RichBlock::BlockQuote(blocks) => {
            for block in blocks {
                write_inline_markdown(block, out);
            }
        }
    }
}

fn render_table_markdown(table: &RichTable, out: &mut String) {
    let has_header = table
        .rows
        .first()
        .is_some_and(|row| !row.cells.is_empty() && row.cells.iter().all(|cell| cell.header));
    if !has_header {
        out.push_str(&super::html::render_block_html(&RichBlock::Table(
            table.clone(),
        )));
        return;
    }
    let columns = table
        .rows
        .iter()
        .map(|row| row.cells.len())
        .max()
        .unwrap_or(0);
    let mut alignments = table.alignments.clone();
    alignments.resize(columns, None);
    if alignments.iter().all(Option::is_none) {
        for (column, alignment) in alignments.iter_mut().enumerate() {
            *alignment = table
                .rows
                .first()
                .and_then(|row| row.cells.get(column))
                .and_then(|cell| cell.align);
        }
    }
    let render_row = |row: &RichRow, out: &mut String| {
        out.push('|');
        for column in 0..columns {
            out.push(' ');
            if let Some(cell) = row.cells.get(column) {
                out.push_str(&plain_cell_text(cell));
            }
            out.push_str(" |");
        }
    };
    render_row(&table.rows[0], out);
    out.push('\n');
    out.push('|');
    for alignment in &alignments {
        out.push(' ');
        out.push_str(align_marker(*alignment));
        out.push_str(" |");
    }
    for row in &table.rows[1..] {
        out.push('\n');
        render_row(row, out);
    }
}

fn indent_lines(text: &str, prefix: &str) -> String {
    text.lines()
        .map(|line| format!("{prefix}{line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn render_list_item_blocks(blocks: &[RichBlock], out: &mut String) {
    let mut first = true;
    for block in blocks {
        match block {
            RichBlock::Paragraph(paragraph) if first => {
                let rendered = if paragraph
                    .align
                    .is_some_and(|align| align != TextAlign::Left)
                {
                    let mut html = String::new();
                    render_aligned_html(paragraph, &mut html);
                    html
                } else {
                    render_runs_markdown(&paragraph.runs, false)
                };
                out.push_str(&rendered);
            }
            other => {
                let mut rendered = String::new();
                render_block_markdown(other, &mut rendered);
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(&indent_lines(&rendered, "    "));
            }
        }
        first = false;
    }
}

fn render_block_markdown(block: &RichBlock, out: &mut String) {
    match block {
        RichBlock::Paragraph(paragraph) => {
            if paragraph
                .align
                .is_some_and(|align| align != TextAlign::Left)
            {
                render_aligned_html(paragraph, out);
            } else {
                out.push_str(&render_runs_markdown(&paragraph.runs, false));
            }
        }
        RichBlock::Heading { level, paragraph } => {
            if paragraph
                .align
                .is_some_and(|align| align != TextAlign::Left)
            {
                render_aligned_html(paragraph, out);
                return;
            }
            for _ in 0..*level {
                out.push('#');
            }
            out.push(' ');
            out.push_str(&render_runs_markdown(&paragraph.runs, false));
        }
        RichBlock::List(list) => {
            for (index, item) in list.items.iter().enumerate() {
                if index > 0 {
                    out.push('\n');
                }
                if list.ordered {
                    out.push_str(&format!("{}. ", list.start + index as u64));
                } else {
                    out.push_str("- ");
                }
                render_list_item_blocks(item, out);
            }
        }
        RichBlock::Table(table) => render_table_markdown(table, out),
        RichBlock::CodeBlock { language, text } => {
            let mut fence = String::from("```");
            while text.contains(&fence) {
                fence.push('`');
            }
            out.push_str(&fence);
            if let Some(language) = language.as_deref() {
                out.push_str(language);
            }
            out.push('\n');
            out.push_str(text.trim_end_matches('\n'));
            out.push('\n');
            out.push_str(&fence);
        }
        RichBlock::BlockQuote(blocks) => {
            let mut inner = String::new();
            render_blocks_markdown(blocks, &mut inner);
            for line in inner.lines() {
                if line.is_empty() {
                    out.push_str(">\n");
                } else {
                    out.push_str(&format!("> {line}\n"));
                }
            }
            while out.ends_with('\n') {
                out.pop();
            }
        }
    }
}

fn render_blocks_markdown(blocks: &[RichBlock], out: &mut String) {
    for (index, block) in blocks.iter().enumerate() {
        if index > 0 {
            out.push_str("\n\n");
        }
        render_block_markdown(block, out);
    }
}

pub fn render_markdown(document: &RichDocument) -> String {
    let mut out = String::new();
    render_blocks_markdown(&document.blocks, &mut out);
    out
}
